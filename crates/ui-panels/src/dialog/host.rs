//! [`DialogHost`]: the dialogs an app has open, as values. One `open`, one `take`.
//!
//! The id-only [`DialogStack`] is the routing structure under it. The host owns the dialog values on top of it,
//! runs them each pass in the order the stack says, queues the startup modals and keeps the results until the app
//! reads them. A dialog's own container binds its open state to the dialog's entry in the host.

use std::any::{Any, TypeId};
use std::collections::VecDeque;
use std::fmt;
use std::ops::{Deref, DerefMut};

use egui::{Context, Ui, ViewportId};
use serde_json::Value;

use super::held::HeldOk;
use super::stack::{DialogId, DialogStack};
use crate::contract::{Pattern, PatternKind, PatternProbe};
use crate::runtime::frame::{PerViewport, Stored};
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

    /// Whether the dialog shows in a window of its own — an immediate viewport beside the document
    /// window, a macOS utility panel's — when the app runs [`DialogHost::run_windowed`], instead of
    /// in the document window's pass. `false` (the default): every dialog shows in the document
    /// window. A windowed dialog stays on the stack and takes its input in its own window.
    fn windowed(&self) -> bool {
        false
    }

    /// The title of the dialog's own window when [`windowed`](StackDialog::windowed) is set;
    /// `None` (the default) for no title.
    fn window_title(&self) -> Option<String> {
        None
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

    /// The answer the dialog keeps when the host closes it from outside: a dialog whose own Cancel answers
    /// [`DialogResult::Ok`] after the user saved something in it returns that answer here, before or after
    /// [`cancelled`](Self::cancelled). `None` (the default) answers [`DialogResult::Cancel`].
    fn answer_on_cancel(&self) -> Option<Self::Result> {
        None
    }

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

    /// Sets every field of `fields` or none, as [`set_json_field`](StackDialog::set_json_field) sets one. The default
    /// sets each field in turn and, on the first refusal, sets the fields [`json_fields`](StackDialog::json_fields)
    /// listed before again, one at a time in key order, and returns the refusal. That is best effort: a field that was
    /// not listed, or whose old value the dialog refuses now (its row is disabled), keeps the batch's value. A dialog
    /// with such fields overrides this and puts its own values back.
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
    fn windowed(&self) -> bool;
    fn window_title(&self) -> Option<String>;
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
    /// The result of a dialog closed from outside, boxed: [`StackDialog::answer_on_cancel`], else
    /// `DialogResult::<D::Result>::Cancel`.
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

    fn windowed(&self) -> bool {
        StackDialog::windowed(self)
    }

    fn window_title(&self) -> Option<String> {
        StackDialog::window_title(self)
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
        Box::new(self.answer_on_cancel().map_or(DialogResult::Cancel, DialogResult::Ok))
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
}

/// Owns an opening's identity from the time it joins the stack until its result is stored.
struct OpenedDialog {
    dialog: Box<dyn AnyStackDialog>,
    serial: u64,
    placement: DialogWindow,
    /// The layer whose body was running when the dialog was opened.
    opener: Option<egui::Id>,
    /// The dialog it was opened from ([`open_child`](DialogHost::open_child)), and the serial of that dialog's
    /// opening, `None` until it opens: the dialog closes when that opening does, whichever other dialogs share either
    /// id.
    parent: Option<(DialogId, Option<u64>)>,
    /// The window it last showed in: the host's, or that of a dialog it was opened over. Its layers end there.
    window: Option<ViewportId>,
}

/// Window placement and failure belong to one opening, just like its accepted answer.
#[derive(Clone, Copy, Default)]
enum DialogWindow {
    #[default]
    New,
    Open {
        size: egui::Vec2,
        position: Option<egui::Pos2>,
    },
    FinishInDocument,
}

impl OpenedDialog {
    fn in_own_window(&self) -> bool {
        self.windowed() && !matches!(self.placement, DialogWindow::FinishInDocument)
    }

    /// The dialog it was opened from, for a child.
    fn parent_id(&self) -> Option<DialogId> {
        self.parent.map(|(parent, _)| parent)
    }

    /// Whether it was opened from one of `openings` (serials).
    fn opened_from(&self, openings: &[u64]) -> bool {
        self.parent.and_then(|(_, serial)| serial).is_some_and(|serial| openings.contains(&serial))
    }

    /// Ends the shown life of its layers, in the window it showed in.
    fn end_shown(&self, ctx: &Context) {
        let window = self.window.unwrap_or_else(|| ctx.viewport_id());
        crate::runtime::overlay::end_stack_dialog_in(ctx, window, self.id());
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

/// The dialogs opened over the dialog the host shows now, for that dialog's own OS window to show
/// ([`show_in_window`]), empty between the shows. One record for the context, at the root viewport: the running host's
/// stands in for those of a host around it.
#[derive(Default)]
struct OverSlot(Option<OverWindow>);

impl Stored for OverSlot {}

impl OverSlot {
    /// Runs `f` on the slot. `f` must not reach the context.
    fn with<R>(ctx: &Context, f: impl FnOnce(&mut Option<OverWindow>) -> R) -> R {
        PerViewport::<Self>::with(ctx, ViewportId::ROOT, |slot| f(&mut slot.0))
    }
}

/// The dialogs opened over one dialog, off the host's list while that dialog shows.
struct OverWindow {
    /// The window the host runs in: a dialog drawn there leaves these to the host.
    host: ViewportId,
    stack: DialogStack,
    /// Bottom first.
    dialogs: Vec<OverDialog>,
    /// Whether the dialog's own window showed them in this pass.
    shown: bool,
}

/// One of [`OverWindow`]'s dialogs, and how its shows of this pass ended.
struct OverDialog {
    /// Its index in the host's list.
    at: usize,
    opened: OpenedDialog,
    id: DialogId,
    place: usize,
    values: Option<crate::runtime::env::AppValues>,
    result: Option<Box<dyn Any + Send>>,
    child: Option<Box<dyn AnyStackDialog>>,
}

/// How the show of one of [`OverWindow`]'s dialogs ended: its answer, or a child it asked for.
struct Settled {
    id: DialogId,
    serial: u64,
    result: Option<Box<dyn Any + Send>>,
    child: Option<Box<dyn AnyStackDialog>>,
}

/// Shows the dialogs opened over the running host dialog in that dialog's own OS window, from its body: the host's
/// window lies under it and would show them covered. Does nothing in the host's window, where the host shows them.
pub(super) fn show_in_window(ui: &mut Ui) {
    if ui.is_sizing_pass() {
        return;
    }
    let ctx = ui.ctx().clone();
    let (window, opener) = (ctx.viewport_id(), ctx.parent_viewport_id());
    // The window opened from the host's is the dialog's own; one opened from inside the dialog is not.
    let Some(mut over) = OverSlot::with(&ctx, |slot| slot.take_if(|over| window != over.host && opener == over.host)) else { return };
    over.shown = true;
    // A hosted question belongs to this window even when the app prefers separate windows.
    // A child that explicitly requests a viewport still opens its own.
    if crate::runtime::env::Env::of(ui).get::<super::DialogPlacement>() == super::DialogPlacement::Viewport {
        crate::runtime::env::with_values(
            ui,
            |values| {
                values.set(super::DialogPlacement::Layer);
            },
            |ui| show_over(ui, &over.stack, &mut over.dialogs),
        );
    } else {
        show_over(ui, &over.stack, &mut over.dialogs);
    }
    OverSlot::with(&ctx, |slot| *slot = Some(over));
}

/// Shows `dialogs` in the running window, bottom first. One that stands in an OS window of its own shows the dialogs
/// opened over it there, as the host's do.
fn show_over(ui: &mut Ui, stack: &DialogStack, dialogs: &mut Vec<OverDialog>) {
    let ctx = ui.ctx().clone();
    let window = ctx.viewport_id();
    // The openings that need no show here: a window over this one showed them, or they close with their parent.
    let mut settled: Vec<u64> = Vec::new();
    let mut next = 0;
    while next < dialogs.len() {
        let at = next;
        next += 1;
        if settled.contains(&dialogs[at].opened.serial) {
            continue;
        }
        let mut family = vec![dialogs[at].opened.serial];
        for dialog in &dialogs[at + 1..] {
            if dialog.opened.opened_from(&family) {
                family.push(dialog.opened.serial);
            }
        }
        // A dialog that finished in an earlier run of the body in this frame stays closed, and what it opened with it.
        if dialogs[at].result.is_some() {
            settled.extend(family);
            continue;
        }
        let (over, rest): (Vec<_>, Vec<_>) = dialogs.drain(at + 1..).partition(|dialog| family.contains(&dialog.opened.serial));
        dialogs.extend(rest);
        let inner = OverWindow { host: window, stack: stack.clone(), dialogs: over, shown: false };
        OverSlot::with(&ctx, |slot| *slot = Some(inner));
        let dialog = &mut dialogs[at];
        dialog.opened.window = Some(window);
        let OverDialog { opened, id, place, values, .. } = dialog;
        let shown = crate::runtime::overlay::stack_place(ui, *place, *id, id.with(0_usize), |ui| show_with(ui, values.clone(), &mut **opened, stack));
        if let Some(child) = dialog.opened.take_child_erased() {
            dialog.child = Some(child);
        }
        let finished = shown.is_some();
        if finished {
            // Its layers are this window's, so they end here.
            crate::runtime::overlay::end_stack_dialog(&ctx, dialog.id);
            dialog.result = shown;
        }
        if let Some(inner) = OverSlot::with(&ctx, Option::take) {
            if inner.shown || finished {
                settled.extend(family);
            }
            dialogs.extend(inner.dialogs);
            // Back in the host's order, which is the order of their places.
            dialogs[at + 1..].sort_by_key(|dialog| dialog.place);
        }
    }
}

/// Shows `dialog` with `values`, those its key has over the app's own.
fn show_with(
    ui: &mut Ui,
    values: Option<crate::runtime::env::AppValues>,
    dialog: &mut dyn AnyStackDialog,
    stack: &DialogStack,
) -> Option<Box<dyn Any + Send>> {
    match values {
        Some(values) => crate::runtime::env::with_env(ui, |overrides| overrides.values = values, |ui| dialog.show_erased(ui, stack)),
        None => dialog.show_erased(ui, stack),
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
    /// parent closes (a contour editor from Layer Style). Over a [`Dialog`](super::Dialog) in an OS window of its own
    /// it shows in that window unless it explicitly requests a viewport of its own.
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
        self.apply_closes(&ctx);
        self.open_next_queued();
        self.finish_hidden_accepted(ui);
        let ids: Vec<DialogId> = self.stack.ids().collect();
        // The ids still to show, bottom first, and the ids shown so far, in the order they took their places. A dialog
        // that closes during the run can move an id above the ones after it (the next open dialog of an id whose first
        // dialog closed), so the ids still to show then take the stack's new order and the places of the pass follow
        // it.
        let mut pending: VecDeque<DialogId> = ids.iter().copied().collect();
        let mut shown_ids: Vec<DialogId> = Vec::with_capacity(ids.len());
        while let Some(id) = pending.pop_front() {
            // A child requested earlier in this run can replace a dialog whose id is still pending.
            // Retire the old opening before its successor uses the same drawing ids.
            if !self.replaced.is_empty() {
                self.release_replaced(&ctx);
            }
            let place = shown_ids.len();
            shown_ids.push(id);
            let Some(at) = self.position_by_id(id) else { continue };
            if self.open[at].in_own_window() {
                continue; // shown by run_windowed in a window of its own
            }
            // The dialog's own ids: by its id, and by how many dialogs of the same id are under it.
            let scope = id.with(shown_ids[..place].iter().filter(|&&under| under == id).count());
            let over = self.take_over_window(&ctx, at, shown_ids.len(), &pending);
            // A host run inside a dialog's body puts its own dialogs here for its run.
            let outer = OverSlot::with(&ctx, |slot| std::mem::replace(slot, over));
            let values = self.values_of(at);
            let stack = &self.stack;
            let dialog = &mut self.open[at];
            let (opener, serial) = (dialog.opener, dialog.serial);
            dialog.window = Some(ctx.viewport_id());
            let shown = crate::runtime::overlay::stack_place_from(ui, place, id, scope, opener, |ui| show_with(ui, values, &mut **dialog, stack));
            // The child is taken after every show, so a request is never left for a later pass; a dialog that just
            // finished would close its child with it, so its request is dropped.
            let child = dialog.take_child_erased();
            let over = OverSlot::with(&ctx, |slot| std::mem::replace(slot, outer)).map(|over| self.put_back(over)).unwrap_or_default();
            shown_ids.extend(over.iter().map(|dialog| dialog.id));
            pending.retain(|id| !shown_ids.contains(id));
            let Some(result) = shown else {
                if !over.is_empty() {
                    self.settle(&ctx, over);
                    // An answer or a request of theirs can close or move dialogs of the stack.
                    pending = self.stack.ids().filter(|id| pending.contains(id)).collect();
                }
                // A dialog that a request from over it replaced is closed, and its own request goes with it.
                if let Some(child) = child.filter(|_| self.open.iter().any(|dialog| dialog.serial == serial)) {
                    // The child is not on this run's `ids`, so it shows from the next pass, as any open during the run.
                    self.open_with_parent(child, Some(id));
                    // A child that replaces an open dialog of its type can move that dialog's id up the stack.
                    pending = self.stack.ids().filter(|id| pending.contains(id)).collect();
                }
                continue;
            };
            // What the dialogs over it answered or asked for in this pass is dropped: they close with it.
            let (mut dialog, shown) = self.remove_at(at);
            if shown {
                dialog.end_shown(&ctx);
            }
            self.store_result(&mut dialog, result);
            self.cancel_orphans(Some(&ctx));
            // The dialogs that closed are off the stack, and the ids still to show take its order.
            pending = self.stack.ids().filter(|id| pending.contains(id)).collect();
        }
        if self.open_next_queued() {
            crate::runtime::frame::request_repaint(&ctx);
        }
    }

    fn apply_closes(&mut self, ctx: &Context) {
        self.release_replaced(ctx);
        for serial in std::mem::take(&mut self.closing) {
            if let Some(at) = self.open.iter().position(|dialog| dialog.serial == serial) {
                self.cancel_at(ctx, at);
            }
        }
    }

    /// Runs every open [`windowed`](StackDialog::windowed) dialog in a window of its own — an
    /// immediate viewport beside the document window, a macOS utility panel's — once per pass,
    /// after [`run`](DialogHost::run), which leaves windowed dialogs alone. Each window is sized to
    /// what its dialog shows and placed at the document window's top right the first pass; closing
    /// the window cancels the dialog. A finished dialog's result is stored exactly as `run` stores
    /// one, so [`take`](DialogHost::take) and the `_by_id` calls see it. While a windowed dialog is
    /// not modeless, the document window behind it stays blocked. If the renderer refuses its
    /// window, the opening is cancelled unless it already has an accepted answer. The next
    /// [`run`](Self::run) finishes that answer in the document.
    pub fn run_windowed(&mut self, ctx: &Context) {
        // A measuring run draws its body in the parent's pass to size it: a window opened there would be the
        // parent's child, closed again when the pass ends (a flashing window, and the textures queued for it lost).
        if crate::runtime::measure::active(ctx) {
            return;
        }
        // A close asked for a windowed dialog without a `Context` lands here too, when the app runs
        // only `run_windowed` this pass.
        self.apply_closes(ctx);
        let windows: Vec<_> = self
            .stack
            .ids()
            .filter_map(|id| {
                let at = self.position_by_id(id)?;
                let dialog = &self.open[at];
                dialog.in_own_window().then_some((id, dialog.serial))
            })
            .collect();
        let mut blocking = None;
        for (id, serial) in windows {
            let Some(at) = self.position_by_id(id) else { continue };
            if self.open[at].serial != serial {
                continue;
            }
            let place = self.stack.ids().position(|open| open == id).unwrap_or_default();
            // The overlay stack in a separate viewport cannot disable this window for a modal above it.
            let blocked = self.stack.ids().skip(place + 1).any(|above| self.position_by_id(above).is_some_and(|i| !self.open[i].modeless()));
            // Each document window has its own host and opens the same dialog under the same key: its window's id
            // takes the document window's, or two documents' panels would share one OS window.
            let viewport = egui::ViewportId::from_hash_of(("craft_windowed_dialog", ctx.viewport_id(), id, serial));
            let title = self.open[at].window_title();
            let (size, at_pos) = match self.open[at].placement {
                DialogWindow::Open { size, position } => (size, position),
                _ => (FIRST_SIZE, ctx.input(|i| i.viewport().outer_rect).map(|r| egui::pos2(r.right() - FIRST_SIZE.x - 40.0, r.top() + 90.0))),
            };
            let mut builder =
                egui::ViewportBuilder::default().with_inner_size(size).with_resizable(false).with_minimize_button(false).with_maximize_button(false);
            if let Some(title) = title {
                builder = builder.with_title(title);
            }
            if let Some(at) = at_pos {
                builder = builder.with_position(at);
            }
            builder = builder.with_close_button(!blocked);
            let shown = ctx.try_show_viewport_immediate(viewport, builder, |ui, _| {
                let close = !blocked && ui.input(|i| i.viewport().close_requested());
                if close && !self.finishes_accepted(at) {
                    return (None, None, size, true);
                }
                let DialogHost { stack, open, key_values, .. } = &mut *self;
                let dialog = &mut open[at];
                let opener = dialog.opener;
                let values = dialog.look_key().and_then(|key| key_values.iter().find(|(at, _)| *at == key)).map(|(_, values)| values.clone());
                // The window is the dialog's frame: its background, then the content inside its margins.
                ui.painter().rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
                let margin = egui::Margin::same(WINDOW_MARGIN);
                let framed = egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                    let (shown, drawn) = crate::runtime::overlay::stack_place_from(ui, place, id, id.with(0usize), opener, |ui| {
                        let answer = crate::runtime::env::with_env(
                            ui,
                            |overrides| {
                                overrides.enabled = Some(!blocked);
                                if let Some(values) = values {
                                    overrides.values = values;
                                }
                            },
                            |ui| dialog.show_erased(ui, stack),
                        );
                        (answer, ui.min_rect())
                    });
                    // The stack place is a child that takes no space in the frame; the frame measures what it drew.
                    ui.expand_to_include_rect(drawn);
                    shown
                });
                let shown = framed.inner;
                let child = dialog.take_child_erased();
                // The content's size with the margins; it never asks for more than it has, so it settles. A sizing
                // pass, or one that drew nothing across, keeps the size: the window would shrink to its margins and
                // the content would never have the room to grow it back.
                let drawn = framed.response.rect.size();
                let content = drawn - margin.sum();
                let want = if ui.is_sizing_pass() || content.min_elem() < 1.0 { size } else { drawn.round() };
                (shown, child, want, close)
            });
            let Some((result, child, want, close)) = shown else {
                if self.finishes_accepted(at) {
                    self.open[at].placement = DialogWindow::FinishInDocument;
                } else {
                    self.cancel_at(ctx, at);
                }
                ctx.request_repaint();
                continue;
            };
            self.open[at].placement = DialogWindow::Open { size: want, position: at_pos };
            if want != size {
                ctx.request_repaint();
            }
            // As in `run`: a dialog that finished or whose window closed would close its child with it, so its request
            // is dropped.
            match result {
                Some(result) => {
                    let Some(at) = self.position_by_id(id) else { continue };
                    let (mut dialog, _) = self.remove_at(at);
                    crate::runtime::overlay::end_stack_dialog(ctx, id);
                    self.store_result(&mut dialog, result);
                    self.cancel_orphans(Some(ctx));
                }
                None if close => {
                    if let Some(at) = self.position_by_id(id) {
                        self.cancel_at(ctx, at);
                    }
                }
                None => {
                    if !self.open[at].modeless() {
                        blocking = Some(place);
                    }
                    if let Some(child) = child {
                        self.open_with_parent(child, Some(id));
                    }
                }
            }
        }
        if let Some(place) = blocking {
            // The panel is a separate window, so it covers no caption area of this one, but the
            // backdrop does: a drag started on a caption move area still moves the window, as
            // behind an in-window modal.
            let on_caption = crate::runtime::overlay::block_behind_window(ctx, place).is_some_and(|p| {
                crate::runtime::windows::WindowHost::of(ctx)
                    .caption_regions(ctx.viewport_id())
                    .is_some_and(|regions| regions.moves.iter().any(|moves| moves.contains(p)))
            });
            if on_caption {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
        }
    }

    /// The app values the dialogs of the dialog's key show with ([`key_env`](DialogHost::key_env)).
    fn values_of(&self, at: usize) -> Option<crate::runtime::env::AppValues> {
        let key = self.open[at].look_key()?;
        self.key_values.iter().find(|(at, _)| *at == key).map(|(_, values)| values.clone())
    }

    /// Takes the dialogs opened over the one at `at`, its children and theirs, off the list while it shows, as far as
    /// they are still to show in this pass; their places start at `place`. `None` when there is none. Every one comes
    /// after its parent on the list, so `at` stays the parent's index.
    fn take_over_window(&mut self, ctx: &Context, at: usize, place: usize, pending: &VecDeque<DialogId>) -> Option<OverWindow> {
        let mut family = vec![self.open[at].serial];
        let mut taken = Vec::new();
        for next in at + 1..self.open.len() {
            let dialog = &self.open[next];
            if dialog.opened_from(&family) {
                family.push(dialog.serial);
                if pending.contains(&dialog.id()) && self.position_by_id(dialog.id()) == Some(next) {
                    taken.push((next, self.values_of(next)));
                }
            }
        }
        if taken.is_empty() {
            return None;
        }
        let last = place + taken.len();
        // From the last one down, so the indexes before it hold.
        let mut dialogs: Vec<OverDialog> = Vec::with_capacity(taken.len());
        for (back, (at, values)) in taken.into_iter().rev().enumerate() {
            let opened = self.open.remove(at);
            dialogs.push(OverDialog { at, id: opened.id(), opened, place: last - 1 - back, values, result: None, child: None });
        }
        dialogs.reverse();
        Some(OverWindow { host: ctx.viewport_id(), stack: self.stack.clone(), dialogs, shown: false })
    }

    /// Puts the dialogs of [`take_over_window`](DialogHost::take_over_window) back where they stood. Returns how the show
    /// of each ended; nothing when their parent's window did not show them and the host is to.
    fn put_back(&mut self, over: OverWindow) -> Vec<Settled> {
        let mut settled = Vec::new();
        for dialog in over.dialogs {
            settled.push(Settled { id: dialog.id, serial: dialog.opened.serial, result: dialog.result, child: dialog.child });
            self.open.insert(dialog.at, dialog.opened);
        }
        if over.shown { settled } else { Vec::new() }
    }

    /// Stores the results of the dialogs a window over the host's showed, then opens the children they asked for. Each
    /// is found by its serial: one step can close or move the dialogs of the next.
    fn settle(&mut self, ctx: &Context, over: Vec<Settled>) {
        let mut asked = Vec::new();
        for Settled { id, serial, result, child } in over {
            match (result, child) {
                (Some(result), _) => {
                    // One whose parent finished in this pass closed with it.
                    let Some(at) = self.open.iter().position(|dialog| dialog.serial == serial) else { continue };
                    let (mut dialog, _) = self.remove_at(at);
                    self.store_result(&mut dialog, result);
                    self.cancel_orphans(Some(ctx));
                }
                (None, Some(child)) => asked.push((id, serial, child)),
                (None, None) => {}
            }
        }
        for (id, serial, child) in asked {
            if self.open.iter().any(|dialog| dialog.serial == serial) {
                self.open_with_parent(child, Some(id));
            }
        }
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
    /// leaves it open and tries the other openings. A measuring run finishes none: it drops what a dialog posts or
    /// announces as it finishes, so the real run closes them.
    fn finish_hidden_accepted(&mut self, ui: &mut Ui) {
        if crate::runtime::measure::active(ui.ctx()) {
            return;
        }
        let mut unfinished = Vec::new();
        while let Some(at) = (0..self.open.len()).find(|&at| {
            let dialog = &self.open[at];
            self.finishes_accepted(at)
                && !unfinished.contains(&dialog.serial)
                && self.position_by_id(dialog.id()) != Some(at)
                && !self.finishing_ancestor(at)
        }) {
            let values = self.values_of(at);
            let dialog = &mut self.open[at];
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
        let (mut dialog, shown) = self.remove_at(at);
        if shown {
            dialog.end_shown(ctx);
        }
        self.store_result(&mut dialog, result);
        self.cancel_orphans(Some(ctx));
        true
    }

    /// Closes the open `D` with [`DialogResult::Cancel`] (and its children), as Esc would, and runs
    /// [`StackDialog::cancelled`] on each. A dialog with a [`StackDialog::answer_on_cancel`] answers that instead.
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
        let (mut dialog, shown) = self.remove_at(at);
        if shown {
            dialog.end_shown(ctx);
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
        self.open.push(OpenedDialog { dialog, serial: self.opens, placement: DialogWindow::New, opener, parent, window: None });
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
                        dialog.end_shown(ctx);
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
                dialog.end_shown(ctx);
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

/// The margin between a windowed dialog's window and its content.
const WINDOW_MARGIN: i8 = 16;

/// The size a windowed dialog's window opens at, until its dialog has drawn in it.
const FIRST_SIZE: egui::Vec2 = egui::Vec2::new(460.0, 480.0);
