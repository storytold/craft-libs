//! [`DialogHost`]: the dialogs an app has open, as values. One `open`, one `take`.
//!
//! The id-only [`DialogStack`] is the routing structure under it. The host owns the dialog values on top of it,
//! runs them each pass in the order the stack says, queues the startup modals and keeps the results until the app
//! reads them. A dialog's own container binds its open state to the dialog's entry in the host.

use std::any::{Any, TypeId};
use std::collections::VecDeque;
use std::fmt;
use std::ops::{Deref, DerefMut};

use egui::{Context, Ui};
use serde_json::Value;

use super::held::HeldOk;
use super::stack::{DialogId, DialogStack};
use crate::contract::{Pattern, PatternKind, PatternProbe};
use crate::runtime::requests::ColorRequest;

/// The color a color row draws in place of a color ([`StackDialog::drawn_colors`]).
pub type DrawnColors = std::sync::Arc<dyn Fn(craft_theme::Srgba) -> craft_theme::Srgba + Send + Sync>;

/// How a dialog on the [`DialogHost`] finished. `T` is the dialog's own answer type: a struct of
/// values for a form, an enum for a prompt with three buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DialogResult<T> {
    /// OK, Enter, or the button the dialog counts as its answer.
    Ok(T),
    /// Cancel, Esc, the close box, or a parent that closed over it.
    Cancel,
}

impl<T> DialogResult<T> {
    /// The answer, or `None` for Cancel.
    pub fn ok(self) -> Option<T> {
        match self {
            DialogResult::Ok(value) => Some(value),
            DialogResult::Cancel => None,
        }
    }
}

/// A dialog the host owns and shows: the app builds the value, [`DialogHost::open`]s it and reads
/// [`DialogHost::take`] on a later pass.
///
/// `show` shows one pass of the dialog's own container. The overlay host makes only the top modal layer
/// interactive; `stack` tells the dialog where it stands. It returns `Some` on the pass the dialog finished; the
/// host removes it then and stores the result. `Send` so a host can live in egui memory behind an
/// `Arc<Mutex<_>>` (stories, tests).
pub trait StackDialog: Any + Send {
    /// What the app reads back. `()` for a notice.
    type Result: Send + 'static;

    /// The id the stack knows the dialog by; stable for the dialog's life
    /// ([`dialog_id`](super::dialog_id) of the dialog's key).
    fn id(&self) -> DialogId;

    /// Whether the dialog is modeless now: current state, so a dialog may change it while open.
    fn modeless(&self) -> bool {
        false
    }

    /// Shows one pass; `Some` when the dialog finished this pass.
    fn show(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<DialogResult<Self::Result>>;

    /// The key of the command the dialog answers for, when it has one. The host keeps it with the
    /// dialog's result, so a [`Cancel`](DialogResult::Cancel) still says which dialog it was
    /// ([`DialogHost::take_keyed`]).
    fn key(&self) -> Option<&str> {
        None
    }

    /// The key [`DialogHost::key_env`] gives the dialog its app values by: the [`key`](StackDialog::key) by default. A
    /// dialog that answers no command but whose look an app may set apart (the Data Recovery question) names one here,
    /// and keeps `key` `None`, so the control channel lists it with no key and its result is kept unkeyed.
    fn look_key(&self) -> Option<&str> {
        self.key()
    }

    /// Which of several dialogs of this type this is, when the app keeps more than one open
    /// (`ParamDialog::instance`). The host replaces an open dialog
    /// only by one of the same type and instance; `None` (the default) is one dialog per type.
    fn instance(&self) -> Option<DialogId> {
        None
    }

    /// A child the dialog asks the host to open over it, taken once after [`show`](StackDialog::show): the host opens
    /// it with [`DialogHost::open_child`] under this dialog (a Replace prompt from a file chooser). `None` (the default)
    /// asks for nothing.
    fn take_child(&mut self) -> Option<ChildDialog> {
        None
    }

    /// Answers OK as a click on the default button would, without drawing: runs what OK runs
    /// (storing remembered values) and returns the answer. `None` when OK is disabled, the answer
    /// is one the dialog offers no enabled button for (a prompt's choice), or the dialog has no
    /// programmatic OK (the default). A dialog that holds its OK files the answer as its button does and returns
    /// `None` ([`held_state`](StackDialog::held_state) is then `Waiting`). If [`confirms_accepted`](Self::confirms_accepted)
    /// is true, confirm returns the held answer once the app accepts it. [`DialogHost::confirm`] calls this method.
    fn confirm(&mut self, _ctx: &Context) -> Option<Self::Result> {
        None
    }

    /// Confirms from the host's UI scope, with [`DialogHost::key_env`] values for this dialog's
    /// [`look_key`](Self::look_key), when the host finishes a hidden dialog with an accepted answer.
    fn confirm_in(&mut self, ui: &Ui) -> Option<Self::Result> {
        self.confirm(ui.ctx())
    }

    /// Whether [`confirm_in`](Self::confirm_in) can finish the accepted answer without showing the dialog.
    /// The default leaves accepted answers for [`show`](Self::show).
    fn confirms_accepted(&self) -> bool {
        false
    }

    /// Where the dialog's held OK stands; `None` (the default) for a dialog whose OK holds nothing now.
    fn held_state(&self) -> Option<HeldOk> {
        None
    }

    /// The canvas the dialog shows the document on, which takes the app's tool input in document points while the
    /// dialog is open: a full-window workspace's. `None` (the default) for a dialog without one.
    fn canvas(&self) -> Option<egui::Id> {
        None
    }

    /// The dialog's values as a JSON object, keyed as [`set_json_field`](StackDialog::set_json_field) takes them:
    /// what automation lists for the open dialog (`ui.inspect`). `None` (the default) for a dialog without values.
    fn json_fields(&self) -> Option<Value> {
        None
    }

    /// Sets the value `field` names, as the user editing that control would (`ui.dialog.set`); a prompt's answer
    /// is its `choice` field, one of the answers it has an enabled button for. `Err` says why the dialog refused:
    /// no such field, a control that takes no input now, or a value the control can't hold. Refuses everything by
    /// default. The host asks for the pass that shows the change; an implementation asks for none.
    fn set_json_field(&mut self, _ctx: &Context, field: &str, _value: Value) -> Result<(), String> {
        Err(FieldRefusal::NoFields.message(field))
    }

    /// The facts a story reports about the dialog's last pass, as [`Outcome::story_facts`](crate::contract::Outcome)
    /// reports a component's: hosted forms keep their component's. Empty by default.
    #[cfg(feature = "testing")]
    #[doc(hidden)]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        crate::testing::StoryOutput::default()
    }

    /// Called when the host closes the dialog from outside with [`DialogResult::Cancel`]
    /// ([`DialogHost::cancel`], a dialog of the same type opened over it, or its parent closing),
    /// so it can release what it holds: a pick ticket (`Files::forget`), an armed dropper. The
    /// dialog's own Cancel button does this itself before it returns. Does nothing by default.
    fn cancelled(&mut self, _ctx: &Context) {}

    /// The requests the dialog raised for its app since the last call (a list edit that takes effect at once, say),
    /// each taken once. The host keeps what is undelivered when the dialog closes, however it closes
    /// ([`DialogHost::take_actions`]). Empty by default.
    fn take_actions(&mut self) -> Vec<Value> {
        Vec::new()
    }

    /// Shows `color` live in the dialog's colour row `key` while a child picker edits it (`None` ends the preview).
    /// Hosted dialogs with colour rows override it; does nothing by default.
    fn preview_color(&mut self, key: &str, color: Option<craft_theme::Srgba>) {
        let _ = (key, color);
    }

    /// The color each color row draws in place of its own, for a host that previews how a color comes out (its
    /// nearest printable one); `None` draws each row's own color. Display only: the values, the color requests and the
    /// accessible values keep the rows' own colors. The hosted parameter and properties dialogs override it; every
    /// other dialog, one with a color choice of its own included, ignores it by default.
    fn drawn_colors(&mut self, drawn: Option<DrawnColors>) {
        let _ = drawn;
    }

    /// A colour row's button press, once; the picked colour is written into row `key` next pass
    /// ([`answer_color`](StackDialog::answer_color)). `None` (the default) for a dialog without colour rows.
    fn take_color_request(&mut self) -> Option<ColorRequest> {
        None
    }

    /// Writes the picked `color` into the colour row `key` a [`ColorRequest`] named. Does nothing by default.
    fn answer_color(&mut self, key: &str, color: craft_theme::Srgba) {
        let _ = (key, color);
    }

    /// Sets every field of `fields` or none, as [`set_json_field`](StackDialog::set_json_field) sets one: the
    /// default snapshots [`json_fields`](StackDialog::json_fields), sets each field in turn and, on the first
    /// refusal, restores the snapshot and returns the refusal.
    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, Value)]) -> Result<(), String> {
        let snapshot = self.json_fields();
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                if let Some(Value::Object(before)) = &snapshot {
                    for (name, old) in before {
                        let _ = self.set_json_field(ctx, name, old.clone());
                    }
                }
                return Err(refusal);
            }
        }
        Ok(())
    }

    /// Whether the dialog has a Reset now. `false` by default.
    fn can_reset(&self) -> bool {
        false
    }

    /// Puts the values back as the dialog's Reset does; the dialog stays open. `false` when it has no Reset (the
    /// default).
    fn reset(&mut self, _ctx: &Context) -> bool {
        false
    }
}

/// Why a dialog refused `ui.dialog.set`; each has one wording, which every dialog's
/// [`set_json_field`](StackDialog::set_json_field) returns through [`message`](FieldRefusal::message).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum FieldRefusal<'a> {
    /// The dialog has no fields.
    NoFields,
    /// The dialog has no field of that name.
    Unknown,
    /// The field's row is hidden or disabled.
    Inactive,
    /// A field automation reads but cannot set.
    ReadOnly,
    /// The field cannot hold this value.
    Rejects(&'a serde_json::Value),
}

impl FieldRefusal<'_> {
    /// The refusal's wording for `field`.
    pub fn message(&self, field: &str) -> String {
        match self {
            FieldRefusal::NoFields => format!("unknown field `{field}`: this dialog has no fields"),
            FieldRefusal::Unknown => format!("unknown field `{field}`"),
            FieldRefusal::Inactive => format!("`{field}` takes no input now: its row is hidden or disabled"),
            FieldRefusal::ReadOnly => format!("`{field}` is read only"),
            FieldRefusal::Rejects(value) => format!("`{field}` can't take {value}"),
        }
    }
}

/// The suite's probe of the stack dialog `T`: `#[pattern(dialog)]` registers through it, so only a `StackDialog`
/// takes the attribute.
#[doc(hidden)]
pub const fn dialog_probe<T: StackDialog + Pattern + 'static>(
    crate_name: &'static str,
    crate_target: &'static str,
    module: &'static str,
    purpose: &'static str,
) -> PatternProbe {
    PatternProbe::kinded::<T>(PatternKind::Dialog, crate_name, crate_target, module, purpose)
}

/// Where a startup modal goes in the queue when several apply at launch (spec question 5).
/// Lower shows first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum StartupStage {
    /// Recover unsaved documents (craft-settings recovery): before anything the user could lose.
    Recovery,
    /// A first-launch offer (craft-keymap's import of another editor's shortcuts): after the
    /// recovery of unsaved work, before any warning.
    Offer,
    /// A warning about this run (PhotoCraft's GPU fallback notice).
    Warning,
    /// The update prompt (craft-update): last, it can wait.
    Update,
}

/// A dialog one open dialog asks the host to open as its child ([`StackDialog::take_child`]).
pub struct ChildDialog(Box<dyn AnyStackDialog>);

impl ChildDialog {
    /// Wraps `dialog` for [`StackDialog::take_child`].
    pub fn new<D: StackDialog>(dialog: D) -> Self {
        Self(Box::new(dialog))
    }
}

impl std::fmt::Debug for ChildDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChildDialog").finish_non_exhaustive()
    }
}

/// Type-erased [`StackDialog`] the host stores.
trait AnyStackDialog: Send {
    fn id(&self) -> DialogId;
    fn modeless(&self) -> bool;
    fn result_type(&self) -> TypeId;
    fn key(&self) -> Option<String>;
    fn look_key(&self) -> Option<String>;
    fn instance(&self) -> Option<DialogId>;
    fn confirm_erased(&mut self, ctx: &Context) -> Option<Box<dyn Any + Send>>;
    fn confirm_in_erased(&mut self, ui: &Ui) -> Option<Box<dyn Any + Send>>;
    fn confirms_accepted(&self) -> bool;
    fn held_state(&self) -> Option<HeldOk>;
    fn canvas(&self) -> Option<egui::Id>;
    fn json_fields(&self) -> Option<Value>;
    fn set_json_field(&mut self, ctx: &Context, field: &str, value: Value) -> Result<(), String>;
    fn show_erased(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<Box<dyn Any + Send>>;
    /// [`StackDialog::take_child`], unwrapped.
    fn take_child_erased(&mut self) -> Option<Box<dyn AnyStackDialog>>;
    /// `DialogResult::<D::Result>::Cancel`, boxed, for a dialog closed from outside.
    fn cancelled(&self) -> Box<dyn Any + Send>;
    /// [`StackDialog::cancelled`].
    fn release(&mut self, ctx: &Context);
    /// [`StackDialog::take_actions`].
    fn take_actions(&mut self) -> Vec<Value>;
    fn preview_color(&mut self, key: &str, color: Option<craft_theme::Srgba>);
    /// [`StackDialog::drawn_colors`].
    fn drawn_colors(&mut self, drawn: Option<DrawnColors>);
    fn take_color_request(&mut self) -> Option<ColorRequest>;
    fn answer_color(&mut self, key: &str, color: craft_theme::Srgba);
    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, Value)]) -> Result<(), String>;
    fn can_reset(&self) -> bool;
    fn reset(&mut self, ctx: &Context) -> bool;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<D: StackDialog> AnyStackDialog for D {
    fn modeless(&self) -> bool {
        StackDialog::modeless(self)
    }

    fn id(&self) -> DialogId {
        StackDialog::id(self)
    }

    fn result_type(&self) -> TypeId {
        TypeId::of::<D>()
    }

    fn key(&self) -> Option<String> {
        StackDialog::key(self).map(str::to_owned)
    }

    fn look_key(&self) -> Option<String> {
        StackDialog::look_key(self).map(str::to_owned)
    }

    fn instance(&self) -> Option<DialogId> {
        StackDialog::instance(self)
    }

    fn confirm_erased(&mut self, ctx: &Context) -> Option<Box<dyn Any + Send>> {
        self.confirm(ctx).map(|result| Box::new(DialogResult::Ok(result)) as Box<dyn Any + Send>)
    }

    fn confirm_in_erased(&mut self, ui: &Ui) -> Option<Box<dyn Any + Send>> {
        self.confirm_in(ui).map(|result| Box::new(DialogResult::Ok(result)) as Box<dyn Any + Send>)
    }

    fn confirms_accepted(&self) -> bool {
        StackDialog::confirms_accepted(self)
    }

    fn held_state(&self) -> Option<HeldOk> {
        StackDialog::held_state(self)
    }

    fn canvas(&self) -> Option<egui::Id> {
        StackDialog::canvas(self)
    }

    fn json_fields(&self) -> Option<Value> {
        StackDialog::json_fields(self)
    }

    fn set_json_field(&mut self, ctx: &Context, field: &str, value: Value) -> Result<(), String> {
        StackDialog::set_json_field(self, ctx, field, value)
    }

    fn show_erased(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<Box<dyn Any + Send>> {
        self.show(ui, stack).map(|result| Box::new(result) as Box<dyn Any + Send>)
    }

    fn take_child_erased(&mut self) -> Option<Box<dyn AnyStackDialog>> {
        self.take_child().map(|ChildDialog(child)| child)
    }

    fn release(&mut self, ctx: &Context) {
        StackDialog::cancelled(self, ctx);
    }

    fn take_actions(&mut self) -> Vec<Value> {
        StackDialog::take_actions(self)
    }

    fn cancelled(&self) -> Box<dyn Any + Send> {
        Box::new(DialogResult::<D::Result>::Cancel)
    }

    fn preview_color(&mut self, key: &str, color: Option<craft_theme::Srgba>) {
        StackDialog::preview_color(self, key, color);
    }

    fn drawn_colors(&mut self, drawn: Option<DrawnColors>) {
        StackDialog::drawn_colors(self, drawn);
    }

    fn take_color_request(&mut self) -> Option<ColorRequest> {
        StackDialog::take_color_request(self)
    }

    fn answer_color(&mut self, key: &str, color: craft_theme::Srgba) {
        StackDialog::answer_color(self, key, color);
    }

    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, Value)]) -> Result<(), String> {
        StackDialog::set_json_fields(self, ctx, fields)
    }

    fn can_reset(&self) -> bool {
        StackDialog::can_reset(self)
    }

    fn reset(&mut self, ctx: &Context) -> bool {
        StackDialog::reset(self, ctx)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The dialogs an app has open, their results, and the startup queue. The app keeps one and
/// calls [`run`](DialogHost::run) once per pass, after its own UI.
///
/// ```ignore
/// if ui.button("Gaussian Blur…").clicked() {
///     dialogs.open(ParamDialog::new("gaussian-blur", "Gaussian Blur", params));
/// }
/// dialogs.run(ui);
/// if let Some(DialogResult::Ok(fields)) = dialogs.take::<ParamDialog>() {
///     doc.run("filter.gaussianBlur", fields.values());
/// }
/// ```
///
/// - One modal at a time: the newest open dialog's layer takes the input ([`DialogStack`] names it). A child opened with [`open_child`](DialogHost::open_child) sits over its
///   parent and closes with it.
/// - Startup modals [`enqueue`](DialogHost::enqueue) in [`StartupStage`] order and open one at a
///   time, each when no modal dialog is open, so the GPU warning and the update prompt never overlap
///   (gap 75). A modeless dialog does not hold them back.
/// - A result stays until [`take`](DialogHost::take)n or until a dialog of the same type and
///   instance is opened again. One open dialog per type and instance: [`open`](DialogHost::open)
///   of a second `ParamDialog` while one with the same [`instance`](StackDialog::instance) is
///   open cancels the first and drops any untaken result of that type and instance (the new
///   dialog's result replaces it). A dialog without an instance is one per type. Dialogs of one
///   type with different instances stay open together, and the `_by_id` calls
///   ([`get_mut_by_id`](DialogHost::get_mut_by_id), [`confirm_by_id`](DialogHost::confirm_by_id),
///   [`cancel_by_id`](DialogHost::cancel_by_id), [`take_by_id`](DialogHost::take_by_id)) reach
///   one of them; the per-type calls reach the most recently opened `D`.
///   [`open_unless_open`](DialogHost::open_unless_open) refuses while any `D` is open and leaves
///   it alone (PhotoCraft's `confirmationPending`).
/// - Every dialog on the stack is one the host holds: [`run`](DialogHost::run) shows each at its place on the
///   stack, so it draws and takes input there.
/// - Automation: [`get`](DialogHost::get) and [`get_mut`](DialogHost::get_mut) reach the open
///   dialog's value for code that knows its type. A script that doesn't goes by id:
///   [`open_dialogs`](DialogHost::open_dialogs) lists every open dialog with its
///   [`json_fields`](StackDialog::json_fields), [`set_json_field`](DialogHost::set_json_field) sets one,
///   and [`confirm_by_id`](DialogHost::confirm_by_id) and [`cancel_by_id`](DialogHost::cancel_by_id) close it,
///   whatever its type.
#[derive(Default)]
pub struct DialogHost {
    stack: DialogStack,
    open: Vec<OpenedDialog>,
    queued: Vec<(StartupStage, Box<dyn AnyStackDialog>)>,
    results: Vec<StoredResult>,
    /// Dialogs another of their type replaced, waiting for the pass's `run` to run their
    /// [`StackDialog::cancelled`] (`open` has no `Context`), each with whether its layers end with it
    /// ([`remove_at`](DialogHost::remove_at)).
    replaced: Vec<(OpenedDialog, bool)>,
    /// The number the last open got ([`open_serial`](DialogHost::open_serial)).
    opens: u64,
    /// Dialogs [`close_by_id`](DialogHost::close_by_id) asked to close, closed by the next `run`
    /// (which has the `Context` a close needs).
    closing: Vec<u64>,
    /// Actions of dialogs that closed before the app took them, by dialog id, in the order raised.
    kept_actions: Vec<(DialogId, Vec<Value>)>,
    /// The layer the dialogs opened now are opened from ([`opened_from`](DialogHost::opened_from)).
    opening_from: Option<egui::Id>,
    /// App values the dialogs of a key show with over the app's ([`key_env`](DialogHost::key_env)).
    key_values: Vec<(String, crate::runtime::env::AppValues)>,
    /// The serials of the dialogs that have already shown in a `run`, wherever they stood on
    /// the stack, and of the dialogs that were modal at the last `run`: a serial showing for
    /// the first time at the top, however it was opened, ends the captures beneath it before
    /// it first shows (`overlay::hold_for_top_dialog`), and a dialog that is the top modal
    /// now but was modeless (or not open) at the last `run` holds from that pass, even when
    /// it held before and turned modeless in between. Revealing a dialog that already showed
    /// beneath the one that closed, or under a modeless dialog that closed, holds nothing,
    /// so a live owner outside or in a modeless dialog keeps its press. Both are rebuilt
    /// from the open dialogs each `run`, so a dialog opened during a `run` counts as new at
    /// the next one, when it first shows.
    shown_dialogs: Vec<u64>,
    modal_last_run: Vec<u64>,
    /// The serial of the top modal at the last `run`, if any: the same top modal again is
    /// established, so an outside owner renewing its capture under it has its press returned
    /// each run -- and, the hold being published after each show
    /// (`overlay::publish_outside_hold`), cannot read it before the host runs either --
    /// while a different top modal (one revealed by the dialog over it closing or turning
    /// modeless) holds nothing that run.
    top_modal_last_run: Option<u64>,
    /// Whether that top modal had a modeless dialog over it at the last `run`: the same
    /// top modal again with nothing over it now was revealed by that dialog closing, so
    /// it holds nothing that run, as a modal revealed by a covering modal closing does,
    /// even though it was already the top modal under the modeless dialog and held the
    /// outside press while covered. From the next run it is established at the top and
    /// holds again.
    top_modal_covered_last_run: bool,
}

/// Owns an opening's identity from the time it joins the stack until its result is stored.
struct OpenedDialog {
    dialog: Box<dyn AnyStackDialog>,
    serial: u64,
    /// The layer whose body was running when the dialog was opened.
    opener: Option<egui::Id>,
    /// The dialog it was opened from ([`open_child`](DialogHost::open_child)), and the serial of that dialog's
    /// opening, `None` until it opens: the dialog closes when that opening does, whichever other dialogs share either
    /// id.
    parent: Option<(DialogId, Option<u64>)>,
}

impl OpenedDialog {
    /// The dialog it was opened from, for a child.
    fn parent_id(&self) -> Option<DialogId> {
        self.parent.map(|(parent, _)| parent)
    }

    /// Whether it was opened from an opening that is not among `open` (serials of the open dialogs).
    fn orphaned(&self, open: &[u64]) -> bool {
        self.parent.and_then(|(_, serial)| serial).is_some_and(|serial| !open.contains(&serial))
    }
}

impl Deref for OpenedDialog {
    type Target = dyn AnyStackDialog;

    fn deref(&self) -> &Self::Target {
        self.dialog.as_ref()
    }
}

impl DerefMut for OpenedDialog {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.dialog.as_mut()
    }
}

/// One open dialog as automation sees it ([`DialogHost::open_dialogs`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct OpenDialog {
    /// The id the `_by_id` calls take.
    pub id: DialogId,
    /// The dialog it was opened from, for a child.
    pub parent: Option<DialogId>,
    /// [`StackDialog::key`].
    pub key: Option<String>,
    /// [`StackDialog::json_fields`].
    pub fields: Option<Value>,
}

/// One open dialog's opening, without its fields ([`DialogHost::openings`]): tells apart dialogs that share an id.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Opening {
    /// The id the `_by_id` calls take.
    pub id: DialogId,
    /// The number of this opening, distinct for every open on the host ([`open_serial`](DialogHost::open_serial) gives
    /// it for the newest opening of an id).
    pub serial: u64,
    /// The serial of the opening it was opened from; `None` for a dialog that is not a child, or whose parent has not
    /// opened yet.
    pub parent_serial: Option<u64>,
    /// [`StackDialog::held_state`] of this opening.
    pub held: Option<HeldOk>,
    /// Whether this opening has an accepted answer and the next host pass can finish it.
    /// The host shows the first opening of an id and uses confirm for hidden openings that support it.
    pub finishes_accepted: bool,
}

/// A finished dialog's answer, with the key the dialog had.
struct StoredResult {
    type_id: TypeId,
    id: DialogId,
    serial: u64,
    instance: Option<DialogId>,
    key: Option<String>,
    result: Box<dyn Any + Send>,
}

impl fmt::Debug for DialogHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DialogHost").field("stack", &self.stack).field("open", &self.open.len()).field("queued", &self.queued.len()).finish()
    }
}

impl DialogHost {
    /// Whether its open stack holds a dialog that is not modeless; current state, so a dialog opened this pass counts.
    /// A queued startup dialog is not shown yet, so it does not count.
    pub fn shows_modal(&self) -> bool {
        self.open.iter().any(|dialog| !dialog.modeless())
    }

    /// An empty host with no open or queued dialogs.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows every dialog keyed `key` ([`StackDialog::look_key`], its `key` unless it names another) with `set`'s app
    /// values over the app's own, its frame, title and footer too: the dialogs whose look stands apart from the app's
    /// other dialogs (an end-edge footer where the root's stands at the start). A later call for the same key adds to
    /// its values.
    pub fn key_env(&mut self, key: impl Into<String>, set: impl FnOnce(&mut crate::runtime::env::AppValues)) {
        let key = key.into();
        match self.key_values.iter_mut().find(|(at, _)| *at == key) {
            Some((_, values)) => set(values),
            None => {
                let mut values = crate::runtime::env::AppValues::default();
                set(&mut values);
                self.key_values.push((key, values));
            }
        }
    }

    /// The routing stack: every open dialog in opening order. The top one takes the input.
    pub fn stack(&self) -> &DialogStack {
        &self.stack
    }

    /// Opens `dialog` on top. Its id goes on the stack now; the dialog shows from the next
    /// [`run`](DialogHost::run), open: a dialog of the same id that closed itself before starts open again, since the
    /// host forgets a removed dialog's open state (`overlay::end_stack_dialog`). Returns the id.
    pub fn open<D: StackDialog>(&mut self, dialog: D) -> DialogId {
        self.open_with_parent(Box::new(dialog), None)
    }

    /// Opens `dialog` unless a dialog of its type is already open; the first keeps the input and
    /// `dialog` is returned in `Err`. Use it for prompts that must not replace each other (a
    /// delete confirmation open when the changed-on-disk question arrives).
    pub fn open_unless_open<D: StackDialog>(&mut self, dialog: D) -> Result<DialogId, D> {
        if self.is_open::<D>() { Err(dialog) } else { Ok(self.open(dialog)) }
    }

    /// [`open_unless_open`](Self::open_unless_open) from inside a pass: a dialog it opens takes the Escape that arrived
    /// in this pass, so the focused component beneath (a canvas's frame part, say) gets no Cancel. Plain `open` has no
    /// `Context`, and the dialog shows from the next pass, after the components beneath have read the key.
    pub fn open_unless_open_in<D: StackDialog>(&mut self, ctx: &Context, dialog: D) -> Result<DialogId, D> {
        let from = self.opening_from.or_else(|| crate::runtime::overlay::drawing_parent(ctx));
        let modal = !dialog.modeless();
        let opened = self.opened_from(from, |host| host.open_unless_open(dialog));
        if opened.is_ok() {
            crate::runtime::overlay::take_keys_for_new_dialog(ctx);
            if modal {
                crate::runtime::overlay::hold_for_new_modal(ctx);
            }
        }
        opened
    }

    /// [`open`](Self::open) from inside a pass: a popup the dialog shows (a popover) is a child of the layer whose body
    /// is running now, as a popup opened in that body is. A flyout that closes on a press outside or on focus leaving
    /// stays open while the user works in a popover one of its panels opened. A modal dialog holds the window from this
    /// pass: the Escape and the AccessKit requests that arrived in it reach nothing beneath it, before its first show.
    pub fn open_in<D: StackDialog>(&mut self, ctx: &Context, dialog: D) -> DialogId {
        let from = self.opening_from.or_else(|| crate::runtime::overlay::drawing_parent(ctx));
        let modal = !dialog.modeless();
        let id = self.opened_from(from, |host| host.open(dialog));
        if modal {
            crate::runtime::overlay::take_keys_for_new_dialog(ctx);
            crate::runtime::overlay::hold_for_new_modal(ctx);
        }
        id
    }

    /// Runs `f`, with `layer` as the layer that the dialogs `f` opens without a parent dialog are opened from: a popup
    /// such a dialog shows is a child of `layer` while `layer` is open, as with [`open_in`](Self::open_in).
    /// `WindowDialogs::with` passes the layer whose body is running.
    pub fn opened_from<R>(&mut self, layer: Option<egui::Id>, f: impl FnOnce(&mut Self) -> R) -> R {
        let outer = std::mem::replace(&mut self.opening_from, layer);
        let out = f(self);
        self.opening_from = outer;
        out
    }

    /// Opens `dialog` as a child of `parent`: shown over it, disabled with it, closed when the
    /// parent closes (a contour editor from Layer Style).
    pub fn open_child<D: StackDialog>(&mut self, dialog: D, parent: DialogId) -> DialogId {
        self.open_with_parent(Box::new(dialog), Some(parent))
    }

    /// Queues a startup modal. It opens when no modal dialog is open and no earlier stage waits;
    /// two of one stage open in `enqueue` order.
    pub fn enqueue<D: StackDialog>(&mut self, stage: StartupStage, dialog: D) {
        let at = self.queued.partition_point(|(queued, _)| *queued <= stage);
        self.queued.insert(at, (stage, Box::new(dialog)));
    }

    /// Runs every open dialog of the host for this pass in stack order, each at its place on the stack; removes the
    /// ones that finished and stores their results; opens the next queued startup modal when no modal dialog is open.
    /// Call once per pass, after the app's own UI. Each pass of a frame shows every dialog again and applies only its
    /// own input. A dialog opened during the run shows from the next pass. A dialog the host removes, here or by a
    /// confirm, cancel or replacing open, ends its shown life at once, so its next open is a first pass. Each dialog's
    /// components take their ids under the dialog's own id, so a dialog keeps them when one under it closes, and a
    /// dialog that opens where a closed one stood takes none of that one's ids.
    pub fn run(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.release_replaced(&ctx);
        for serial in std::mem::take(&mut self.closing) {
            if let Some(at) = self.open.iter().position(|dialog| dialog.serial == serial) {
                self.cancel_at(&ctx, at);
            }
        }
        self.open_next_queued();
        // A dialog newly taking the top, however it was opened (plain `open` and `open_child`
        // have no `Context`, a child request and the startup queue open inside `run`): the
        // captures beneath it end before it first shows, and a press this pass claimed for an
        // owner beneath it is returned for its own capture, so the covered dialog retains no
        // chord for a pass it no longer reads. That is the top dialog, modal or modeless: a
        // hosted dialog registers its shortcut only while topmost, so a modeless cover ends
        // it too, while leaving live owners outside any dialog their press. A modal newly
        // taking effect under a modeless cover (it turned modal, or opened under one) holds
        // likewise, keeping the modeless dialogs above it. Revealing a dialog that already
        // held the top (the one over it closed, or turned modeless) holds nothing.
        // Capture lifecycle follows the displayed dialogs, the first opening of each id
        // in stack order, as `sync_stack` and the show below do: a hidden opening under
        // an id already shown is no top, no modal and no cover, and counts as shown only
        // from the run it first displays.
        let displayed: Vec<usize> =
            (0..self.open.len()).filter(|&at| self.open[..at].iter().all(|dialog| dialog.id() != self.open[at].id())).collect();
        let open_serials: Vec<u64> = displayed.iter().map(|&at| self.open[at].serial).collect();
        let top_dialog = displayed.last().map(|&at| (self.open[at].id(), self.open[at].serial, self.open[at].modeless()));
        let top_modal_place = displayed.iter().rposition(|&at| !self.open[at].modeless());
        let top_modal_at = top_modal_place.map(|place| displayed[place]);
        let top_modal = top_modal_at.map(|at| (self.open[at].id(), self.open[at].serial));
        // Every dialog open now shows in this run, so each counts as shown from the next run
        // on, wherever it stands: two dialogs opening before one run both show in it, and
        // revealing the lower one later holds nothing. A dialog opened during the run is not
        // among them and counts as new at the next run, when it first shows.
        let top_dialog_new = top_dialog.is_some_and(|(_, serial, _)| !self.shown_dialogs.contains(&serial));
        // The modal hold runs first, before a new top dialog's own hold: when a modal newly
        // takes effect under a modeless dialog that also newly took the top (both opened
        // before this run, or the modal turned modal the run the modeless dialog opened over
        // it), the outside and beneath-modal presses are the modal's to return, tagged for
        // the modal or a dialog above it, and the modal's own press stays its own through
        // the top dialog's hold (`keep`). A top modal that was modeless at the last run --
        // it turned modal, turned modal again after a modeless spell, or opened under a
        // modeless cover -- needs that hold, while one that was already modal at the last
        // run, revealed by the dialog over it closing or turning modeless, holds nothing
        // that run. The same top modal as the last run is established: an owner outside any
        // dialog renewing its capture under it has its press returned each run, and the hold
        // published after the last show kept it from reading the press before this run, so
        // it claims no later press either. A modal that only opens or turns modal for this
        // run was not published before it, so a press an outside owner already read in the
        // app UI ahead of this run is that owner's, as the modal had not shown yet; from
        // the next run the published hold covers it.
        let mut modal_keep: Vec<DialogId> = Vec::new();
        if let Some(place) = top_modal_place
            && let Some((id, serial)) = top_modal
        {
            let above: Vec<DialogId> = displayed[place + 1..].iter().map(|&at| self.open[at].id()).collect();
            if !self.modal_last_run.contains(&serial) {
                // Only a modal newly taking effect keeps its own press through a new
                // modeless top's hold: it turned modal, or opened, the run the modeless
                // dialog took the top over it. An established or just-revealed modal
                // beneath a dialog newly taking the top is covered like any dialog
                // beneath it, so a capture it registered only while topmost ends and
                // its press returns for the covering dialog; the established modal
                // still holds the outside press below.
                modal_keep.push(id);
                crate::runtime::overlay::hold_for_top_dialog(&ctx, id, true, &above, &[]);
            } else if self.top_modal_last_run == Some(serial) && self.top_modal_covered_last_run && above.is_empty() {
                // Revealed by the modeless dialog over it closing: it was already the top
                // modal while covered and held the outside press then, but the reveal
                // itself holds nothing, so lift the hold published after the last show
                // and an owner reading after this run takes its press this pass. The
                // hold is republished after the show below, so it holds from the next
                // run, when it stands established at the top.
                crate::runtime::overlay::publish_outside_hold(&ctx, None);
            } else if self.top_modal_last_run == Some(serial) {
                crate::runtime::overlay::hold_outside_for_modal(&ctx, id, &above);
            }
        }
        if let Some((id, serial, modeless)) = top_dialog
            && top_dialog_new
            && top_modal.map(|(_, modal_serial)| modal_serial) != Some(serial)
        {
            crate::runtime::overlay::hold_for_top_dialog(&ctx, id, !modeless, &[], &modal_keep);
        }
        // The dialogs under this run's top modal: captures their owners renew while showing
        // under it (a sampling row's Escape) end after the show, below, so none claims the
        // next pass's press from under the modal.
        let under_modal: Vec<DialogId> =
            top_modal_place.map(|place| displayed[..place].iter().map(|&at| self.open[at].id()).collect()).unwrap_or_default();
        let top_modal_serial = top_modal.map(|(_, serial)| serial);
        let modal_serials_at_start: Vec<u64> =
            displayed.iter().map(|&at| &self.open[at]).filter(|dialog| !dialog.modeless()).map(|dialog| dialog.serial).collect();
        self.shown_dialogs.clone_from(&open_serials);
        self.modal_last_run.clone_from(&modal_serials_at_start);
        self.top_modal_last_run = top_modal_serial;
        self.top_modal_covered_last_run = top_modal_place.is_some_and(|place| place + 1 < displayed.len());
        self.finish_hidden_accepted(ui);
        let ids: Vec<DialogId> = self.stack.ids().collect();
        // The ids still to show, bottom first, and the ids shown so far, in the order they took their places. A dialog
        // that closes during the run can move an id above the ones after it (the next open dialog of an id whose first
        // dialog closed), so the ids still to show then take the stack's new order and the places of the pass follow
        // it.
        let mut pending: VecDeque<DialogId> = ids.iter().copied().collect();
        let mut shown_ids: Vec<DialogId> = Vec::with_capacity(ids.len());
        while let Some(id) = pending.pop_front() {
            let place = shown_ids.len();
            shown_ids.push(id);
            let Some(at) = self.position_by_id(id) else { continue };
            // The dialog's own ids: by its id, and by how many dialogs of the same id are under it.
            let scope = id.with(shown_ids[..place].iter().filter(|&&under| under == id).count());
            let stack = &self.stack;
            let dialog = &mut self.open[at];
            let opener = dialog.opener;
            let values = dialog.look_key().and_then(|key| self.key_values.iter().find(|(at, _)| *at == key)).map(|(_, values)| values.clone());
            let shown = crate::runtime::overlay::stack_place_from(ui, place, id, scope, opener, |ui| match values {
                Some(values) => crate::runtime::env::with_env(ui, |overrides| overrides.values = values, |ui| dialog.show_erased(ui, stack)),
                None => dialog.show_erased(ui, stack),
            });
            // The child is taken after every show, so a request is never left for a later pass; a dialog that just
            // finished would close its child with it, so its request is dropped.
            let child = dialog.take_child_erased();
            let Some(result) = shown else {
                if let Some(child) = child {
                    // The child is not on this run's `ids`, so it shows from the next pass, as any open during the run.
                    self.open_with_parent(child, Some(id));
                    // A child that replaces an open dialog of its type can move that dialog's id up the stack.
                    pending = self.stack.ids().filter(|id| pending.contains(id)).collect();
                }
                continue;
            };
            let (mut dialog, shown) = self.remove_at(at);
            if shown {
                crate::runtime::overlay::end_stack_dialog(&ctx, id);
            }
            self.store_result(&mut dialog, result);
            self.cancel_orphans(Some(&ctx));
            // The dialogs that closed are off the stack, and the ids still to show take its order.
            pending = self.stack.ids().filter(|id| pending.contains(id)).collect();
        }
        // End what owners under this run's top modal renewed while showing under it, unless
        // that modal closed or turned modeless during the show and revealed them. A modal
        // opened during the run, or queued below, holds at the next run instead, when it
        // first shows and a press claimed beneath it can still be returned.
        if top_modal_serial.is_some_and(|serial| self.open.iter().any(|dialog| dialog.serial == serial && !dialog.modeless())) {
            crate::runtime::overlay::end_captures_under_modal(&ctx, &under_modal);
        }
        if self.open_next_queued() {
            crate::runtime::frame::request_repaint(&ctx);
        }
        // Publish the established modal's hold on outside captures for the next pass, so an
        // owner reading in the app UI ahead of the host (the window move and size modes)
        // takes no press under it and this run's return is not undoing a read. The modal
        // standing at the end of the show holds when it was the top modal at the start, or
        // newly took effect or opened during the show (a child request, the startup queue):
        // its first show is then covered too. A modal revealed by the dialog over it
        // closing or turning modeless during the show was modal at the start but not the
        // top modal, so it publishes no hold and holds nothing in the pass it is revealed,
        // as a modal that closed or turned modeless publishes none; from the next run the
        // revealed modal is the top modal at the start and holds again.
        let displayed_now: Vec<usize> =
            (0..self.open.len()).filter(|&at| self.open[..at].iter().all(|dialog| dialog.id() != self.open[at].id())).collect();
        let standing_place = displayed_now.iter().rposition(|&at| !self.open[at].modeless());
        let standing = standing_place.map(|place| (self.open[displayed_now[place]].id(), self.open[displayed_now[place]].serial));
        // A top modal covered by a modeless dialog at the start and standing at the top
        // at the end was revealed by that dialog closing during the show: like a modal
        // revealed by a covering modal, it publishes no hold, so the next pass is the
        // reveal pass that holds nothing and the one after holds again.
        let revealed_during_show = standing_place.is_some_and(|place| place + 1 == displayed_now.len())
            && top_modal_place.is_some_and(|place| place + 1 < displayed.len())
            && standing.map(|(_, serial)| serial) == top_modal_serial;
        let publish = standing.and_then(|(id, serial)| {
            (!revealed_during_show
                && (top_modal_serial == Some(serial) || !open_serials.contains(&serial) || !modal_serials_at_start.contains(&serial)))
            .then_some(id)
        });
        crate::runtime::overlay::publish_outside_hold(&ctx, publish);
    }

    /// Takes the open dialog at `at` off the host and the stack; [`cancel_orphans`](DialogHost::cancel_orphans) then
    /// closes the dialogs opened from it. The stack holds one entry per id, so while another open dialog has the same
    /// id, the entry stays for that dialog. The flag is `true` when the dialog was the first open dialog of its id,
    /// the one [`run`](DialogHost::run) shows: the layers shown under the id are its own and end with it.
    fn remove_at(&mut self, at: usize) -> (OpenedDialog, bool) {
        let shown = self.position_by_id(self.open[at].id()) == Some(at);
        let dialog = self.open.remove(at);
        self.sync_stack();
        (dialog, shown)
    }

    /// Closes hidden dialogs with their accepted answers. [`run`](DialogHost::run) shows only the first dialog of an
    /// id. A hidden dialog waits for an ancestor that can finish its accepted answer to close and cancel it.
    /// Confirmation inherits the same keyed values as showing the dialog. If a dialog returns no answer, the host
    /// leaves it open and tries the other openings.
    fn finish_hidden_accepted(&mut self, ui: &mut Ui) {
        let mut unfinished = Vec::new();
        while let Some(at) = (0..self.open.len()).find(|&at| {
            let dialog = &self.open[at];
            self.finishes_accepted(at)
                && !unfinished.contains(&dialog.serial)
                && self.position_by_id(dialog.id()) != Some(at)
                && !self.finishing_ancestor(at)
        }) {
            let dialog = &mut self.open[at];
            let values = dialog.look_key().and_then(|key| self.key_values.iter().find(|(at, _)| *at == key)).map(|(_, values)| values.clone());
            let result = match values {
                Some(values) => crate::runtime::env::with_env(ui, |overrides| overrides.values = values, |ui| dialog.confirm_in_erased(ui)),
                None => dialog.confirm_in_erased(ui),
            };
            let Some(result) = result else {
                unfinished.push(self.open[at].serial);
                continue;
            };
            // A hidden dialog shows no layers of its own to end.
            let (mut dialog, _) = self.remove_at(at);
            self.store_result(&mut dialog, result);
            self.cancel_orphans(Some(ui.ctx()));
        }
    }

    fn finishes_accepted(&self, at: usize) -> bool {
        let dialog = &self.open[at];
        dialog.held_state() == Some(HeldOk::Accepted) && (dialog.confirms_accepted() || self.position_by_id(dialog.id()) == Some(at))
    }

    /// Whether an ancestor can finish its accepted answer. The walk checks at most one step per open dialog.
    fn finishing_ancestor(&self, at: usize) -> bool {
        let parent = |at: usize| {
            let (_, serial) = self.open[at].parent?;
            let serial = serial?;
            self.open.iter().position(|dialog| dialog.serial == serial)
        };
        std::iter::successors(parent(at), |&at| parent(at)).take(self.open.len()).any(|at| self.finishes_accepted(at))
    }

    /// Builds the stack in opening order. Each id has one entry with the parent of its first open dialog.
    fn sync_stack(&mut self) {
        // Each id with the parent of its first open dialog, the one `run` shows.
        let mut order: Vec<(DialogId, Option<DialogId>)> = Vec::new();
        for dialog in &self.open {
            if !order.iter().any(|(id, _)| *id == dialog.id()) {
                order.push((dialog.id(), dialog.parent_id().filter(|parent| *parent != dialog.id())));
            }
        }
        let mut stack = DialogStack::default();
        for (id, parent) in order {
            stack.push(id, parent);
        }
        self.stack = stack;
    }

    /// The result of the last `D` that finished or was cancelled, once. `None` when no result
    /// waits: it was taken already, or no `D` has finished. Opening a `D` drops an untaken result
    /// of the type; if that `open` replaced a `D` that was still open, the replaced one's
    /// `Cancel` waits instead. Results are per type, so the app tells two `D` apart by what the
    /// result carries (a key, a tag). A `D` opened with an instance ([`StackDialog::instance`])
    /// keeps its result apart, for [`take_keyed`](DialogHost::take_keyed) and
    /// [`take_by_id`](DialogHost::take_by_id).
    pub fn take<D: StackDialog>(&mut self) -> Option<DialogResult<D::Result>> {
        let at = self.results.iter().rposition(|stored| stored.type_id == TypeId::of::<D>() && stored.instance.is_none())?;
        self.take_at::<D>(at).map(|(result, _)| result)
    }

    /// The result of the last `D` that finished or was cancelled, whatever its instance, with the
    /// key the dialog had ([`StackDialog::key`]), once: the key tells which command it was, a
    /// `Cancel` after a replace-by-open included. `None` key for a dialog without one.
    pub fn take_keyed<D: StackDialog>(&mut self) -> Option<(DialogResult<D::Result>, Option<String>)> {
        let at = self.results.iter().rposition(|stored| stored.type_id == TypeId::of::<D>())?;
        self.take_at::<D>(at)
    }

    /// [`take`](DialogHost::take) for the dialog `id` names, among several `D` of different
    /// instances.
    pub fn take_by_id<D: StackDialog>(&mut self, id: DialogId) -> Option<DialogResult<D::Result>> {
        let at = self.results.iter().rposition(|stored| stored.type_id == TypeId::of::<D>() && stored.id == id)?;
        self.take_at::<D>(at).map(|(result, _)| result)
    }

    /// Takes the result of the opening identified by this host's [`open_serial`](Self::open_serial).
    /// A replacement cancel uses the serial of the dialog being replaced. As with [`take`](Self::take), a later
    /// opening or result for the same type and instance can displace an untaken result.
    pub fn take_by_open_serial<D: StackDialog>(&mut self, serial: u64) -> Option<DialogResult<D::Result>> {
        let at = self.results.iter().rposition(|stored| stored.type_id == TypeId::of::<D>() && stored.serial == serial)?;
        self.take_at::<D>(at).map(|(result, _)| result)
    }

    fn take_at<D: StackDialog>(&mut self, at: usize) -> Option<(DialogResult<D::Result>, Option<String>)> {
        let stored = self.results.remove(at);
        let result = stored.result.downcast::<DialogResult<D::Result>>().ok()?;
        Some((*result, stored.key))
    }

    /// Answers the open `D` with OK, as its default button would (for automation: no pointer, no
    /// pass): runs what OK runs, closes the dialog and its children, and keeps the answer for
    /// [`take`](DialogHost::take). `false` when no `D` is open, OK is disabled, `D` has no
    /// programmatic OK, or `D` holds its OK: the answer is filed for the app
    /// ([`held_state`](DialogHost::held_state) says `Waiting`), and a `confirm` after the app accepted it
    /// closes the dialog with it.
    pub fn confirm<D: StackDialog>(&mut self, ctx: &Context) -> bool {
        match self.position::<D>() {
            Some(at) => self.confirm_at(ctx, at),
            None => false,
        }
    }

    /// Where the held OK of the open dialog `id` names stands ([`StackDialog::held_state`]); `None` when no such dialog
    /// is open or its OK holds nothing now.
    pub fn held_state(&self, id: DialogId) -> Option<HeldOk> {
        self.held_state_with_open_serial(id)?.1
    }

    /// The opening serial and held OK state for the dialog [`confirm_by_id`](Self::confirm_by_id) addresses.
    /// If dialogs share the ID, this follows that action's first match. The outer `None` means no such dialog is
    /// open. An opening with no held OK has a serial and a `None` state.
    pub fn held_state_with_open_serial(&self, id: DialogId) -> Option<(u64, Option<HeldOk>)> {
        let dialog = &self.open[self.position_by_id(id)?];
        Some((dialog.serial, dialog.held_state()))
    }

    /// The canvas of the most recently opened dialog that shows the document on one ([`StackDialog::canvas`]): where
    /// the app's tool input in document points goes while it is open. `None` when no open dialog has one.
    pub fn canvas(&self) -> Option<egui::Id> {
        self.open.iter().rev().find_map(|dialog| dialog.canvas())
    }

    /// [`confirm`](DialogHost::confirm) for the open dialog `id` names, whatever its type.
    pub fn confirm_by_id(&mut self, ctx: &Context, id: DialogId) -> bool {
        match self.position_by_id(id) {
            Some(at) => self.confirm_at(ctx, at),
            None => false,
        }
    }

    /// Refuses (returns `false`) while a child is open over the dialog: the child's answer comes first, as the
    /// disabled parent shows on screen.
    fn confirm_at(&mut self, ctx: &Context, at: usize) -> bool {
        if self.stack.has_child(self.open[at].id()) {
            return false;
        }
        let Some(result) = self.open[at].confirm_erased(ctx) else { return false };
        let id = self.open[at].id();
        let (mut dialog, shown) = self.remove_at(at);
        if shown {
            crate::runtime::overlay::end_stack_dialog(ctx, id);
        }
        self.store_result(&mut dialog, result);
        self.cancel_orphans(Some(ctx));
        true
    }

    /// Closes the open `D` with [`DialogResult::Cancel`] (and its children), as Esc would, and runs
    /// [`StackDialog::cancelled`] on each.
    pub fn cancel<D: StackDialog>(&mut self, ctx: &Context) -> bool {
        match self.position::<D>() {
            Some(at) => self.cancel_at(ctx, at),
            None => false,
        }
    }

    /// Passes a child picker's live colour to the open dialog `id` names ([`StackDialog::preview_color`]); does
    /// nothing when no dialog has that id.
    pub fn preview_color(&mut self, id: DialogId, key: &str, color: Option<craft_theme::Srgba>) {
        if let Some(dialog) = self.open.iter_mut().find(|dialog| dialog.id() == id) {
            dialog.preview_color(key, color);
        }
    }

    /// Gives the open dialog with this `id` the color its color rows draw ([`StackDialog::drawn_colors`]); does nothing
    /// when no dialog has that id or the dialog does not override it. When several openings share the id, the first
    /// one takes it, as with [`confirm_by_id`](DialogHost::confirm_by_id).
    pub fn drawn_colors(&mut self, id: DialogId, drawn: Option<DrawnColors>) {
        if let Some(dialog) = self.open.iter_mut().find(|dialog| dialog.id() == id) {
            dialog.drawn_colors(drawn);
        }
    }

    /// [`cancel`](DialogHost::cancel) for the open dialog `id` names, whatever its type.
    pub fn cancel_by_id(&mut self, ctx: &Context, id: DialogId) -> bool {
        match self.position_by_id(id) {
            Some(at) => self.cancel_at(ctx, at),
            None => false,
        }
    }

    /// Asks for the open dialog `id` names to close as a cancel, for a caller with no `Context`
    /// (a service that drops the request the dialog answers). The close lands at the next
    /// [`run`](DialogHost::run); asking again before then, or for a dialog that is not open, does
    /// nothing more. A later opening with the same id keeps its own lifetime.
    pub fn close_by_id(&mut self, id: DialogId) {
        if let Some(serial) = self.position_by_id(id).map(|at| self.open[at].serial)
            && !self.closing.contains(&serial)
        {
            self.closing.push(serial);
        }
    }

    fn cancel_at(&mut self, ctx: &Context, at: usize) -> bool {
        let id = self.open[at].id();
        let (mut dialog, shown) = self.remove_at(at);
        if shown {
            crate::runtime::overlay::end_stack_dialog(ctx, id);
        }
        dialog.release(ctx);
        let result = dialog.cancelled();
        self.store_result(&mut dialog, result);
        self.cancel_orphans(Some(ctx));
        true
    }

    /// The open dialogs in opening order (the top one last), with their fields.
    pub fn open_dialogs(&self) -> Vec<OpenDialog> {
        self.open
            .iter()
            .map(|dialog| OpenDialog { id: dialog.id(), parent: dialog.parent_id(), key: dialog.key(), fields: dialog.json_fields() })
            .collect()
    }

    /// The open dialogs' openings in opening order (the top one last), each with its serial, the serial of the opening
    /// it was opened from, its held OK state, and whether it can finish its accepted answer on the next pass.
    pub fn openings(&self) -> Vec<Opening> {
        self.open
            .iter()
            .enumerate()
            .map(|(at, dialog)| Opening {
                id: dialog.id(),
                serial: dialog.serial,
                parent_serial: dialog.parent.and_then(|(_, serial)| serial),
                held: dialog.held_state(),
                finishes_accepted: self.finishes_accepted(at),
            })
            .collect()
    }

    /// Sets `field` of the open dialog `id` names ([`StackDialog::set_json_field`]), whatever its type.
    pub fn set_json_field(&mut self, ctx: &Context, id: DialogId, field: &str, value: Value) -> Result<(), String> {
        match self.open.iter_mut().find(|dialog| dialog.id() == id) {
            Some(dialog) => {
                let answer = dialog.set_json_field(ctx, field, value);
                if answer.is_ok() {
                    ctx.request_repaint();
                }
                answer
            }
            None => Err("no such dialog".to_owned()),
        }
    }

    /// The top-most open dialog's pending [`ColorRequest`] with its id; the app opens a colour picker over it and
    /// answers through [`answer_color`](DialogHost::answer_color).
    pub fn take_color_request(&mut self) -> Option<(DialogId, ColorRequest)> {
        self.open.iter_mut().rev().find_map(|dialog| {
            let id = dialog.id();
            dialog.take_color_request().map(|request| (id, request))
        })
    }

    /// Writes the picked `color` into colour row `key` of the open dialog `id`.
    pub fn answer_color(&mut self, id: DialogId, key: &str, color: craft_theme::Srgba) {
        if let Some(dialog) = self.open.iter_mut().find(|dialog| dialog.id() == id) {
            dialog.answer_color(key, color);
        }
    }

    /// Sets every field of `fields` on the open dialog `id` or none ([`StackDialog::set_json_fields`]).
    pub fn set_json_fields(&mut self, ctx: &Context, id: DialogId, fields: &[(String, Value)]) -> Result<(), String> {
        match self.open.iter_mut().find(|dialog| dialog.id() == id) {
            Some(dialog) => {
                let answer = dialog.set_json_fields(ctx, fields);
                if answer.is_ok() {
                    ctx.request_repaint();
                }
                answer
            }
            None => Err("no such dialog".to_owned()),
        }
    }

    /// Runs the reset of the open dialog `id`; `false` for an unknown id or a dialog without a Reset.
    pub fn reset_by_id(&mut self, ctx: &Context, id: DialogId) -> bool {
        let Some(dialog) = self.open.iter_mut().find(|dialog| dialog.id() == id) else { return false };
        let done = dialog.reset(ctx);
        if done {
            ctx.request_repaint();
        }
        done
    }

    /// Whether the open dialog `id` has a Reset now; `false` for an unknown id.
    pub fn can_reset_by_id(&self, id: DialogId) -> bool {
        self.open.iter().find(|dialog| dialog.id() == id).is_some_and(|dialog| dialog.can_reset())
    }

    /// The open dialog `id` ([`dialog_id`](super::dialog_id) of its key) as `Any`, for an app with
    /// many dialog types that looks the top one up by id and downcasts.
    pub fn get_dyn(&self, id: DialogId) -> Option<&dyn Any> {
        self.open.iter().find(|dialog| dialog.id() == id).map(|dialog| dialog.as_any())
    }

    /// [`get_dyn`](DialogHost::get_dyn), mutably.
    pub fn get_dyn_mut(&mut self, id: DialogId) -> Option<&mut dyn Any> {
        self.open.iter_mut().find(|dialog| dialog.id() == id).map(|dialog| dialog.as_any_mut())
    }

    /// The first open `D` with `id`. Other dialog types with the same ID are ignored.
    pub fn get_by_id<D: StackDialog>(&self, id: DialogId) -> Option<&D> {
        self.open[self.position_by_id_of::<D>(id)?].as_any().downcast_ref()
    }

    /// The open `D`, for the app to feed (a preview image) or a script to read.
    pub fn get<D: StackDialog>(&self) -> Option<&D> {
        self.open.iter().rfind(|dialog| dialog.result_type() == TypeId::of::<D>())?.as_any().downcast_ref()
    }

    /// [`get`](DialogHost::get), mutably.
    pub fn get_mut<D: StackDialog>(&mut self) -> Option<&mut D> {
        self.open.iter_mut().rfind(|dialog| dialog.result_type() == TypeId::of::<D>())?.as_any_mut().downcast_mut()
    }

    /// [`get_mut`](DialogHost::get_mut) for the open `D` that `id` names.
    pub fn get_mut_by_id<D: StackDialog>(&mut self, id: DialogId) -> Option<&mut D> {
        let at = self.position_by_id_of::<D>(id)?;
        self.open[at].as_any_mut().downcast_mut()
    }

    /// The live `D` of this opening, while it is still open on this host.
    pub fn get_by_open_serial<D: StackDialog>(&self, serial: u64) -> Option<&D> {
        self.open.iter().find(|dialog| dialog.serial == serial)?.as_any().downcast_ref()
    }

    /// [`get_by_open_serial`](Self::get_by_open_serial), mutably.
    pub fn get_mut_by_open_serial<D: StackDialog>(&mut self, serial: u64) -> Option<&mut D> {
        self.open.iter_mut().find(|dialog| dialog.serial == serial)?.as_any_mut().downcast_mut()
    }

    /// The most recently opened `D`.
    fn position<D: StackDialog>(&self) -> Option<usize> {
        self.open.iter().rposition(|dialog| dialog.result_type() == TypeId::of::<D>())
    }

    fn position_by_id(&self, id: DialogId) -> Option<usize> {
        self.open.iter().position(|dialog| dialog.id() == id)
    }

    /// The actions the app has not taken yet, of the open dialog `id` names and of earlier dialogs of that id that
    /// closed, oldest first, each once. A dialog's actions survive its close (finish, confirm, cancel, a replacing open
    /// or its parent closing), so the app drains them before it settles the dialog's result.
    pub fn take_actions(&mut self, id: DialogId) -> Vec<Value> {
        let mut actions = Vec::new();
        self.kept_actions.retain_mut(|(kept, list)| {
            if *kept == id {
                actions.append(list);
            }
            *kept != id
        });
        if let Some(dialog) = self.open.iter_mut().find(|dialog| dialog.id() == id) {
            actions.extend(dialog.take_actions());
        }
        actions
    }

    /// Moves what a dialog leaving the host still holds for the app into `kept_actions`.
    fn keep_actions(&mut self, dialog: &mut dyn AnyStackDialog) {
        let actions = dialog.take_actions();
        if !actions.is_empty() {
            self.kept_actions.push((dialog.id(), actions));
        }
    }

    fn position_by_id_of<D: StackDialog>(&self, id: DialogId) -> Option<usize> {
        self.open.iter().position(|dialog| dialog.id() == id && dialog.result_type() == TypeId::of::<D>())
    }

    fn store_result(&mut self, dialog: &mut OpenedDialog, result: Box<dyn Any + Send>) {
        self.keep_actions(&mut **dialog);
        let (type_id, instance) = (dialog.result_type(), dialog.instance());
        self.results.retain(|stored| stored.type_id != type_id || stored.instance != instance);
        self.results.push(StoredResult { type_id, id: dialog.id(), serial: dialog.serial, instance, key: dialog.key(), result });
    }

    /// The newest live opening of `id`: a number distinct for every open on this host, the same while the dialog
    /// stays open. A dialog's id is the same at every open of its key, so the serial distinguishes one opening from
    /// the next. `None` when `id` is not open.
    pub fn open_serial(&self, id: DialogId) -> Option<u64> {
        self.open.iter().rfind(|dialog| dialog.id() == id).map(|dialog| dialog.serial)
    }

    /// Like [`open_serial`](Self::open_serial), restricted to the dialog type `D`.
    /// Use [`get_by_open_serial`](Self::get_by_open_serial) to access this exact opening after capturing its serial.
    pub fn open_serial_by_id<D: StackDialog>(&self, id: DialogId) -> Option<u64> {
        self.open.iter().rfind(|dialog| dialog.id() == id && dialog.result_type() == TypeId::of::<D>()).map(|dialog| dialog.serial)
    }

    fn open_with_parent(&mut self, dialog: Box<dyn AnyStackDialog>, parent: Option<DialogId>) -> DialogId {
        let (type_id, instance) = (dialog.result_type(), dialog.instance());
        self.results.retain(|stored| stored.type_id != type_id || stored.instance != instance);
        if let Some(at) = self.open.iter().position(|open| open.result_type() == type_id && open.instance() == instance) {
            let (mut old, shown) = self.remove_at(at);
            let result = old.cancelled();
            self.store_result(&mut old, result);
            self.replaced.push((old, shown));
            self.cancel_orphans(None);
        }
        let id = dialog.id();
        self.opens += 1;
        // The child belongs to the opening of `parent` that the by-id calls reach, the one `run` shows.
        let parent = parent.map(|parent| (parent, self.position_by_id(parent).map(|at| self.open[at].serial)));
        let opener = if parent.is_none() { self.opening_from } else { None };
        // A child opened before its parent was belongs to the parent's first opening.
        for child in &mut self.open {
            if child.parent == Some((id, None)) {
                child.parent = Some((id, Some(self.opens)));
            }
        }
        self.open.push(OpenedDialog { dialog, serial: self.opens, opener, parent });
        self.sync_stack();
        id
    }

    /// Closes, with `Cancel`, the open dialogs whose parent closed, and the dialogs opened from those: each goes with
    /// the opening it was opened from, whichever other dialogs share its id or its parent's. Only the first open
    /// dialog of an id ends the layers shown under the id ([`remove_at`](DialogHost::remove_at)). Without a `Context`
    /// their [`StackDialog::cancelled`] waits for the next `run`.
    fn cancel_orphans(&mut self, ctx: Option<&Context>) {
        let firsts: Vec<u64> = self.stack.ids().filter_map(|id| self.position_by_id(id)).map(|at| self.open[at].serial).collect();
        let mut orphans = Vec::new();
        loop {
            let open: Vec<u64> = self.open.iter().map(|dialog| dialog.serial).collect();
            let Some(at) = self.open.iter().position(|dialog| dialog.orphaned(&open)) else { break };
            let dialog = self.open.remove(at);
            let shown = firsts.contains(&dialog.serial);
            orphans.push((dialog, shown));
        }
        if orphans.is_empty() {
            return;
        }
        orphans.sort_by_key(|(dialog, _)| dialog.serial);
        self.sync_stack();
        for (mut dialog, shown) in orphans {
            let result = dialog.cancelled();
            self.store_result(&mut dialog, result);
            match ctx {
                Some(ctx) => {
                    if shown {
                        crate::runtime::overlay::end_stack_dialog(ctx, dialog.id());
                    }
                    dialog.release(ctx);
                    self.keep_actions(&mut *dialog);
                }
                None => self.replaced.push((dialog, shown)),
            }
        }
    }

    /// Runs [`StackDialog::cancelled`] on the dialogs `open` closed without a `Context`.
    fn release_replaced(&mut self, ctx: &Context) {
        for (mut dialog, shown) in std::mem::take(&mut self.replaced) {
            if shown {
                crate::runtime::overlay::end_stack_dialog(ctx, dialog.id());
            }
            dialog.release(ctx);
            self.keep_actions(&mut *dialog);
        }
    }

    /// Opens the first queued startup modal if no modal dialog is open. Modeless dialogs (a tool window) stay open
    /// beside it.
    fn open_next_queued(&mut self) -> bool {
        if self.shows_modal() || self.queued.is_empty() {
            return false;
        }
        let (_, dialog) = self.queued.remove(0);
        self.open_with_parent(dialog, None);
        true
    }

    /// Whether `D` is open.
    pub fn is_open<D: StackDialog>(&self) -> bool {
        self.get::<D>().is_some()
    }

    /// Whether any dialog is open or a startup modal waits: the app's shortcuts and canvas input
    /// are blocked meanwhile (`any_modal` answers for the frame).
    pub fn is_empty(&self) -> bool {
        self.open.is_empty() && self.queued.is_empty()
    }
}
