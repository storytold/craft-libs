//! `FormDialog<V>`: the one typed-value form loop. A dialog that edits one value `V` through a `Bind` keeps the values
//! it opened with, writes the bind as the body edits, settles the footer (OK and Reset) in the pass the body ran and
//! answers with the accepted value. `ParamDialog` is a `FormDialog<DialogFields>`.

use super::dialog::{ResetFooter, ResetPick, accepts_button, extra_button, hinted};
use super::host_requests::HostRequests;
use crate::choice::Checkbox;
use crate::contract::{Bind, BodyCx, Props as _, Remember as _, Show as _, ShowContainer as _, Validity, pressed};
use crate::display::Kbd;
use crate::layout_components::Row;
use crate::runtime::commands::Commands as _;
use crate::runtime::requests::HostAnswer;

use crate::dialog::{ButtonPlace, Dialog, DialogOutput, HeldAnswer};

use crate::runtime::env::{Env, EnvValue, Label, with_env};

use crate::runtime::focus::Initial;
use crate::runtime::overlay::CloseReason;
use crate::runtime::words::CommonWords;

use crate::sections::{DialogRole, FooterButton};

use craft_behavior::edit_history::EditHistory;
use craft_behavior::{CancelReason, EditEvent, Mixed, Value};

use craft_keymap::{Chord, Key, Mods};
use egui::{Response, Ui};

use std::cell::{Cell, RefCell};

use std::ops::{Deref, DerefMut};

use std::rc::Rc;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The words a form dialog adds beside the common OK and Cancel.
    pub struct FormDialogWords {
        preview: "formDialog.preview" = "Preview";
        preview_on: "formDialog.previewOn" = "Preview on";
        preview_off: "formDialog.previewOff" = "Preview off";
        /// The one closing button of a form without OK ([`FormButtons::Close`]).
        close: "formDialog.close" = "Close";
    }
}

/// The buttons a form dialog's footer starts with, before its [extra buttons](FormDialog::extra_buttons).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FormButtons {
    /// OK and Cancel (Reset while Alt is held).
    #[default]
    OkCancel,
    /// No OK: one button with `DialogRole::Cancel`, labelled by [`cancel_label`](FormDialog::cancel_label) or Close.
    /// The work is in the extra buttons, whose [`FormOutput::picked`] indexes still start at 2. Enter picks the one
    /// enabled extra button with `DialogRole::Accept` when there is one, and does nothing otherwise. Nothing is filed
    /// as a held OK, and [`FormCx::accept`] does nothing.
    Close,
}

/// The dialog's own undo history of its value while it is open: made on the opening pass, stepped by Undo and Redo.
#[derive(Clone)]
struct History<V>(Option<EditHistory<V>>);

/// The latest explicit Undo or Redo applied to a form's values.
#[derive(Clone, Copy, Default, PartialEq, crate::contract::MemoProps)]
pub(super) struct HistoryRevision(pub(super) u64);

impl EnvValue for HistoryRevision {
    fn root() -> Self {
        Self::default()
    }
}

impl<V> Default for History<V> {
    fn default() -> Self {
        History(None)
    }
}

/// The values the dialog opened with, taken after the body's first pass.
#[derive(Clone)]
struct Opened<V>(Option<V>);

impl<V> Default for Opened<V> {
    fn default() -> Self {
        Opened(None)
    }
}

/// What the footer of an owner-less Preview check box keeps while the dialog is open: the box is off.
#[derive(Clone, Default)]
struct PreviewOff(bool);

/// Resolve a proposal before painting or announcing a shortcut. A binding may refuse or correct it.
fn apply_preview(cx: &mut BodyCx<'_>, owner: Option<&mut Bind<'_, bool>>, before: bool, proposed: bool, label: &str) -> bool {
    let Some(owner) = owner else {
        cx.memory::<PreviewOff>().0 = !proposed;
        return proposed;
    };
    let mut bind = owner.reborrow();
    if bind.is_given() {
        // The caller takes the proposed value from FormOutput for a non-writing binding.
        return match bind.validity(&proposed) {
            crate::contract::Validity::Refuse(_) => before,
            crate::contract::Validity::Fix(value) => value,
            _ => proposed,
        };
    }
    if bind.write(cx, &EditEvent::set(Mixed::Same(before), proposed, label.into(), None))
        && let Some(Mixed::Same(effective)) = bind.read(cx)
    {
        return effective;
    }
    before
}

/// The value a binding holds this pass; `None` while it holds none (a kept or mixed binding).
pub(crate) fn read_bind<T: Value>(bind: &mut Bind<'_, T>) -> Option<T> {
    match bind.reborrow().get() {
        Some(Mixed::Same(value)) => Some(value),
        _ => None,
    }
}

/// Writes `value` through a binding as one step. A given binding keeps its value: the app takes the dialog's reports.
pub(crate) fn write_bind<T: Value>(bind: &mut Bind<'_, T>, value: T) {
    let before = bind.reborrow().get().unwrap_or(Mixed::Mixed);
    let _ = bind.reborrow().apply(&EditEvent::set(before, value, Arc::from(""), None));
}

/// What a form body sees: the dialog's body context, whether this is the pass the dialog opened in, the answers the
/// host gave since the last pass and the requests the body files for the host.
pub struct FormCx<'a, 'b> {
    cx: &'a mut BodyCx<'b>,
    first: bool,
    answers: Vec<HostAnswer>,
    requests: &'a mut HostRequests,
    accept: bool,
}

impl FormCx<'_, '_> {
    /// Whether this is the pass the dialog opened in: the body fills its defaults then.
    pub fn first(&self) -> bool {
        self.first
    }

    /// The host's answers to earlier requests, once: the body writes them into its value.
    pub fn take_answers(&mut self) -> Vec<HostAnswer> {
        std::mem::take(&mut self.answers)
    }

    /// The requests this pass's body files for the host (colour, path, eyedropper).
    pub fn requests(&mut self) -> &mut HostRequests {
        self.requests
    }

    /// The body's activation is the OK press: a double click or Enter on a grid cell, say. After the body, the dialog
    /// takes it as a press of OK while the values can be accepted. Under [`held`](FormDialog::held) it files the values
    /// and stays open for the app's answer (nothing while an answer is out); with
    /// [`accept_stays_open`](FormDialog::accept_stays_open) it reports the pick and stays open; otherwise it closes as
    /// `CloseReason::Activated` with the value. A measuring run and a form without OK ([`FormButtons::Close`]) take
    /// none.
    pub fn accept(&mut self) {
        self.accept = true;
    }
}

impl<'b> Deref for FormCx<'_, 'b> {
    type Target = BodyCx<'b>;

    fn deref(&self) -> &BodyCx<'b> {
        self.cx
    }
}

impl DerefMut for FormCx<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.cx
    }
}

/// What a form dialog reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct FormOutput<V> {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The index of the footer button picked in this pass, in the order `ResetFooter::buttons` gives them, then the
    /// [`extra_buttons`](FormDialog::extra_buttons) from 2 on, then the [`reset_button`](FormDialog::reset_button). A [`FormCx::accept`] that leaves the dialog open is
    /// OK's pick, 0. Without OK ([`FormButtons::Close`]) Close is 1 and the extras keep their indexes.
    pub picked: Option<usize>,
    /// The value accepted by OK or a closing extra button, including a settled held answer.
    pub accepted: Option<V>,
    /// The value after the pass when it differs from the bind's at the start of the pass, the dialog opened in this pass or
    /// Reset was picked in it: a bind that does not write through applies it. After Reset it is the value the bind's check
    /// accepted (its `Fix` in place of the reset value); a reset the check refuses reports none.
    pub value: Option<V>,
    /// OK or an accepting extra button was picked in this pass and [`FormDialog::refuses_ok`] left the dialog open.
    pub(super) ok_refused: bool,
    /// What the body asked of the host in this pass.
    pub requests: HostRequests,
    /// Whether the [`preview`](FormDialog::preview) check box is on after the pass; false without one. Holding the
    /// box to compare leaves it as it was until the release.
    pub preview_on: bool,
    /// Whether the Preview check box is on and held: the host shows the unfiltered picture while it is.
    pub comparing: bool,
}

type FooterExtraFn<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

type OnResetFn<'a> = Box<dyn FnMut(&mut BodyCx<'_>) + 'a>;

type EditedFn<'a> = Box<dyn Fn(&mut BodyCx<'_>) -> bool + 'a>;

type EditedWithFn<'a, V> = Box<dyn Fn(&V, &V, &mut BodyCx<'_>) -> bool + 'a>;
type ResetWithFn<'a, V> = Box<dyn Fn(&V, &V, &mut BodyCx<'_>) -> V + 'a>;

/// A dialog over one value `V`.
///
/// - The bind holds the value. [`own`](FormDialog::own) binds the dialog's memory instead, and the value starts from
///   `V::default()` each time the dialog opens.
/// - Keys: Enter is OK unless the body owns it or [`enter_confirms`](FormDialog::enter_confirms) is off, Escape cancels. Holding Alt turns Cancel into Reset, which restores
///   the value from when the dialog opened (and runs [`on_reset`](FormDialog::on_reset) for what the body keeps).
/// - With [`reset_button`](FormDialog::reset_button) the footer always shows a Reset button, which does the same.
/// - The body returns whether the value can be accepted; OK is enabled while it can and `ok_enabled` is true. The
///   body's own activation (a double click on a cell) is OK through [`FormCx::accept`].
/// - [`buttons`](FormDialog::buttons) with [`FormButtons::Close`] leaves out OK, for a form whose work is in its extra
///   buttons.
/// - With [`history`](FormDialog::history), Cmd/Ctrl+Z and Shift+Cmd/Ctrl+Z step the dialog's own value; a drag or a
///   typing run is one step.
/// - The footer goes across the foot, the Preview check box and the footer controls at its start edge; with
///   [`button_place`](FormDialog::button_place) `ButtonPlace::Side` the buttons stand in a column beside the body, with the Preview check
///   box and the footer controls under them.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern)]
#[pattern(probe(FormDialog<'static, bool>))]
pub struct FormDialog<'a, V: Value + Default> {
    title: Label,
    bind: Bind<'a, V>,
    fresh: bool,
    open: Option<Bind<'a, bool>>,
    ok_label: Option<Label>,
    /// OK keeps the primary look under `DialogFooterLook::Start` (`accent_ok`).
    accent_ok: bool,
    /// The start places of OK and Cancel (`button_places`).
    button_places: Option<(u8, u8)>,
    ok_key: &'static str,
    ok_access_key: Option<char>,
    cancel_label: Option<Label>,
    ok_hint: Option<Label>,
    cancel_hint: Option<Label>,
    buttons: FormButtons,
    ok_enabled: bool,
    ok_reason: Option<Label>,
    alt_resets: bool,
    /// Whether the footer includes an explicit Reset button (`reset_button`).
    reset_button: bool,
    initial_focus: Initial,
    outer_gesture: bool,
    history: bool,
    collection_body: bool,
    closable: bool,
    close_unchanged: bool,
    accept_stays_open: bool,
    enter_confirms: bool,
    opens_on_field: bool,
    button_place: ButtonPlace,
    footer_extra: Option<FooterExtraFn<'a>>,
    footer_before_preview: bool,
    /// The Preview check box when shown, over its owner's bind or (`None`) the footer's memory.
    preview: Option<Option<Bind<'a, bool>>>,
    preview_key: Option<(char, Chord)>,
    extra_buttons: Vec<FooterButton>,
    /// Set by the body while OK has to leave the dialog open ([`FormDialog::refuses_ok`]).
    refuses_ok: Option<Rc<Cell<bool>>>,
    shaped: Option<Box<dyn FnOnce(Dialog<'a>) -> Dialog<'a> + 'a>>,
    answers: Vec<HostAnswer>,
    reset_with: Option<ResetWithFn<'a, V>>,
    /// Whether the values count as edited, in place of their comparison with the opening ones.
    edited_with: Option<EditedWithFn<'a, V>>,
    on_reset: Option<OnResetFn<'a>>,
    /// Whether what the body keeps in its own memory differs from the opening: counts as an edit for Reset.
    kept_edited: Option<EditedFn<'a>>,
    /// The host's opening values: each pass given them keeps them as the values Reset restores.
    opening: Option<V>,
    /// Where OK files the values instead of closing; a refusal shows until the values change.
    held: Option<&'a mut HeldAnswer<V>>,
    automation_key: Option<Arc<str>>,
}

impl<'a, V: Value + Default> FormDialog<'a, V> {
    /// A dialog titled `title` over the value in `bind`.
    pub fn new(title: impl Into<Label>, bind: Bind<'a, V>) -> Self {
        FormDialog {
            title: title.into(),
            bind,
            fresh: false,
            open: None,
            ok_label: None,
            accent_ok: false,
            button_places: None,
            ok_key: "ok",
            ok_access_key: None,
            cancel_label: None,
            ok_hint: None,
            cancel_hint: None,
            buttons: FormButtons::OkCancel,
            ok_enabled: true,
            ok_reason: None,
            alt_resets: true,
            reset_button: false,
            initial_focus: Initial::FirstField,
            outer_gesture: false,
            history: false,
            collection_body: false,
            closable: true,
            close_unchanged: false,
            accept_stays_open: false,
            enter_confirms: true,
            opens_on_field: false,
            button_place: ButtonPlace::Foot,
            footer_extra: None,
            footer_before_preview: false,
            preview: None,
            preview_key: None,
            extra_buttons: Vec::new(),
            refuses_ok: None,
            shaped: None,
            answers: Vec::new(),
            reset_with: None,
            edited_with: None,
            opening: None,
            on_reset: None,
            kept_edited: None,
            held: None,
            automation_key: None,
        }
    }

    /// Gives the dialog node the automation key `key`; the footer's OK, Cancel and extra buttons take `<key>.ok` (or the
    /// [`ok_key`](FormDialog::ok_key) part), `<key>.cancel` and `<key>.<part>` under it. Without a key nothing is keyed.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// OK files the values in `held` and the dialog stays open; a refusal shows through `Dialog::refusal` until the
    /// values change, and an accepted answer closes it.
    pub fn held(mut self, held: &'a mut HeldAnswer<V>) -> Self {
        self.held = Some(held);
        self
    }

    /// A dialog that keeps its value in its own memory while it is open.
    pub fn own(title: impl Into<Label>) -> Self {
        FormDialog { fresh: true, ..FormDialog::new(title, Bind::kept()) }
    }

    /// Binds the open state to `open`.
    pub fn opened(mut self, open: Bind<'a, bool>) -> Self {
        self.open = Some(open);
        self
    }

    /// The accepting button's label when it is not OK.
    pub fn ok_label(mut self, label: impl Into<Label>) -> Self {
        self.ok_label = Some(label.into());
        self
    }

    /// OK keeps the primary look in a footer at the start edge (`DialogFooterLook::Start`), where accepting buttons
    /// otherwise look like the others (`FooterButton::accented`). Other footer looks accent it anyway.
    pub fn accent_ok(mut self, on: bool) -> Self {
        self.accent_ok = on;
        self
    }

    /// Stands OK at `ok` and Cancel at `cancel` in a footer row that orders by start places (`FooterButton::start_place`,
    /// `DialogFooterLook::Start` and `End`), the extra buttons at theirs: production FilmCraft's Export Frame (OK,
    /// Cancel) and voice-over settings (Discard take, Cancel, OK).
    pub fn button_places(mut self, ok: u8, cancel: u8) -> Self {
        self.button_places = Some((ok, cancel));
        self
    }

    /// The accepting button's key part under the dialog's key when it is not `ok`, where an app's automation names it
    /// otherwise (a Done button keyed `apply`).
    pub fn ok_key(mut self, part: &'static str) -> Self {
        self.ok_key = part;
        self
    }

    /// The letter that presses the accepting button with Alt on Windows and Linux, underlined while Alt is held where the
    /// shown label has it (`FooterButton::access_key`). The bare letter does nothing. Without it the button has no letter.
    /// Holding Alt still turns Cancel into Reset unless [`alt_resets(false)`](FormDialog::alt_resets) is set too.
    /// Under [`FormButtons::Close`], which has no such button, it does nothing.
    pub fn ok_access_key(mut self, letter: char) -> Self {
        self.ok_access_key = Some(letter);
        self
    }

    /// The second button's label when it is not Cancel (Close under [`FormButtons::Close`]).
    pub fn cancel_label(mut self, label: impl Into<Label>) -> Self {
        self.cancel_label = Some(label.into());
        self
    }

    /// What OK does: its tooltip while it can be pressed. While it cannot, [`ok_reason`](FormDialog::ok_reason) shows.
    pub fn ok_hint(mut self, hint: impl Into<Label>) -> Self {
        self.ok_hint = Some(hint.into());
        self
    }

    /// What the second button does: its tooltip while it closes the dialog. Reset, which it turns into while Alt is
    /// held, shows none.
    pub fn cancel_hint(mut self, hint: impl Into<Label>) -> Self {
        self.cancel_hint = Some(hint.into());
        self
    }

    /// The buttons the footer starts with; [`FormButtons::OkCancel`] by default.
    pub fn buttons(mut self, buttons: FormButtons) -> Self {
        self.buttons = buttons;
        self
    }

    /// Whether OK can be pressed; Enter does nothing while it cannot.
    pub fn ok_enabled(mut self, on: bool) -> Self {
        self.ok_enabled = on;
        self
    }

    /// Why OK is disabled: the tooltip of the disabled button.
    pub fn ok_reason(mut self, reason: impl Into<Label>) -> Self {
        self.ok_reason = Some(reason.into());
        self
    }

    /// Whether holding Alt turns the second button into Reset; the default is true.
    pub fn alt_resets(mut self, on: bool) -> Self {
        self.alt_resets = on;
        self
    }

    /// Whether the footer has a Reset button; the default is false. It is always enabled and does what Alt's Reset does:
    /// it sets the value of [`reset_with`](FormDialog::reset_with) (the opening value without it), runs
    /// [`on_reset`](FormDialog::on_reset) and keeps the dialog open. Its placement follows
    /// [`ResetFooter::reset_button`], and its automation key is `reset_button`, which no extra button may use.
    /// A form without OK ([`FormButtons::Close`]) shows no Reset button.
    pub fn reset_button(mut self, on: bool) -> Self {
        self.reset_button = on;
        self
    }

    /// Whether the dialog holds one outer gesture over its fields, from open to close.
    pub fn outer_gesture(mut self, on: bool) -> Self {
        self.outer_gesture = on;
        self
    }

    /// Where focus goes when the form opens.
    pub fn initial_focus(mut self, initial: Initial) -> Self {
        self.initial_focus = initial;
        self
    }

    /// Whether the dialog keeps an undo history of its value while it is open: Undo and Redo step it, after a focused
    /// text field's own steps. A change becomes a step once no gesture runs in the body, so a drag or a typing run is
    /// one step. Off by default.
    pub fn history(mut self, on: bool) -> Self {
        self.history = on;
        self
    }

    /// While the body has `refuses` set, a pick of OK or of an accepting extra button leaves the dialog open and files
    /// no answer; [`FormOutput::ok_refused`] says so. The buttons stay enabled, so the pick is still reported. A close
    /// guard the caller sets through `shaped` replaces this one: when it lets the pick close the dialog, the pick
    /// answers with the values and nothing is refused.
    pub(super) fn refuses_ok(mut self, refuses: Rc<Cell<bool>>) -> Self {
        self.refuses_ok = Some(refuses);
        self
    }

    /// Whether the body is one collection that owns the scroll.
    pub fn collection_body(mut self, on: bool) -> Self {
        self.collection_body = on;
        self
    }

    /// Whether the title row has a close action.
    pub fn closable(mut self, on: bool) -> Self {
        self.closable = on;
        self
    }

    /// While no value differs from the one the dialog opened with, a Close button stands in place of OK and Cancel (as
    /// a Properties dialog does); the first edit brings them back. A [`reset_button`](FormDialog::reset_button) stays
    /// beside Close.
    pub fn close_unchanged(mut self, on: bool) -> Self {
        self.close_unchanged = on;
        self
    }

    /// Whether OK keeps the dialog open when it is picked, until the host answers with a close (an export asks for a
    /// path first, say). The body closes it with `FormCx::request_close_as`; the Reset footer is unchanged.
    pub fn accept_stays_open(mut self, on: bool) -> Self {
        self.accept_stays_open = on;
        self
    }

    /// Whether Enter, left untaken by the focused part, is OK; the default is true. Off, only a click (or the
    /// button's own keys) gives OK, as Export As starts only from its Export button.
    pub fn enter_confirms(mut self, on: bool) -> Self {
        self.enter_confirms = on;
        self
    }

    /// Whether the dialog opens with its first field focused whatever the root's `DialogFocus` says
    /// (`Initial::Field`): a dialog that opens to be typed in, as a rename does. Off (the default), it opens as the
    /// root says.
    pub fn opens_on_field(mut self, on: bool) -> Self {
        self.opens_on_field = on;
        self
    }

    /// Controls before the buttons in the footer.
    pub fn footer_extra(mut self, extra: impl FnMut(&mut Ui) + 'a) -> Self {
        self.footer_extra = Some(Box::new(extra));
        self.footer_before_preview = false;
        self
    }

    /// Controls in the footer before the shared Preview box instead of after it.
    pub fn footer_before_preview(mut self, extra: impl FnMut(&mut Ui) + 'a) -> Self {
        self.footer_extra = Some(Box::new(extra));
        self.footer_before_preview = true;
        self
    }

    /// The Preview check box, first in the footer: the host previews the value while it is on, and the unfiltered
    /// picture while it is held ([`FormOutput::comparing`]). With `on`, the box reads and writes that bind (a kept
    /// bind starts on). Without it, every open starts with the box on, and the dialog keeps it off while it stays open.
    pub fn preview(mut self, on: Option<Bind<'a, bool>>) -> Self {
        self.preview = Some(on);
        self
    }

    /// An optional Alt access key for the Preview checkbox. Only the drawing top modal captures it;
    /// nested dialogs and popups retain their own keys. An unmapped character behaves like no shortcut.
    pub fn preview_key(mut self, key: Option<char>) -> Self {
        self.preview_key = key.and_then(|letter| Key::from_char(letter).map(|key| (letter.to_ascii_uppercase(), Chord::new(Mods::ALT, key))));
        self
    }

    /// Where the buttons stand (`Dialog::button_place`): across the foot by default; `ButtonPlace::Side` puts them in a
    /// column beside the body, with the Preview check box and the footer controls under them, as Photoshop's
    /// button-column dialogs.
    pub fn button_place(mut self, place: ButtonPlace) -> Self {
        self.button_place = place;
        self
    }

    /// Footer buttons after OK and Cancel. Each keeps the dialog open and reports its pick, except an `Alternative`
    /// without `stays_open(true)`, which closes and accepts the value, and a `Cancel`, which closes and cancels the
    /// form. An `Accept` extra is disabled while OK is, so Enter does not pick it; use `DialogRole::Other` for an
    /// action that stays available. The caller reads the button's semantic index from [`FormOutput::picked`].
    pub fn extra_buttons(mut self, buttons: impl IntoIterator<Item = FooterButton>) -> Self {
        self.extra_buttons = buttons.into_iter().map(extra_button).collect();
        self
    }

    /// Changes the built [`Dialog`] before it shows, for the settings this type has no setter for.
    pub fn shaped(mut self, shape: impl FnOnce(Dialog<'a>) -> Dialog<'a> + 'a) -> Self {
        self.shaped = Some(Box::new(shape));
        self
    }

    /// The host's answers to earlier requests; the body reads them with [`FormCx::take_answers`].
    pub fn answers(mut self, answers: Vec<HostAnswer>) -> Self {
        self.answers = answers;
        self
    }

    /// The value Reset sets, given the current value, the one from when the dialog opened and the body's context (the
    /// dialog's own memory); without it Reset sets the opening value.
    pub fn reset_with(mut self, target: impl Fn(&V, &V, &mut BodyCx<'_>) -> V + 'a) -> Self {
        self.reset_with = Some(Box::new(target));
        self
    }

    /// Whether the values count as edited, given the current values, the ones from when the dialog opened and the body's
    /// context (the dialog's own memory); without it they do while they differ from the opening ones. For a dialog
    /// whose Reset target moves ([`reset_with`](FormDialog::reset_with)), so Reset is enabled only while it changes
    /// something. [`kept_edited`](FormDialog::kept_edited) still adds to it.
    pub fn edited_with(mut self, edited: impl Fn(&V, &V, &mut BodyCx<'_>) -> bool + 'a) -> Self {
        self.edited_with = Some(Box::new(edited));
        self
    }

    /// The opening values the host keeps: Reset restores them and the edited check compares with them. Each pass given
    /// them stores them, so a host that moves its baseline (a seed after the open) passes the new one. Without them the
    /// first pass's values are the opening values.
    pub fn opening(mut self, opening: V) -> Self {
        self.opening = Some(opening);
        self
    }

    /// Runs when Reset is picked, for what the body keeps in its own memory.
    pub fn on_reset(mut self, restore: impl FnMut(&mut BodyCx<'_>) + 'a) -> Self {
        self.on_reset = Some(Box::new(restore));
        self
    }

    /// Says whether what the body keeps in its own memory (what [`on_reset`](FormDialog::on_reset) restores) differs from
    /// the opening: it counts as an edit, so Reset is enabled when only that changed.
    pub fn kept_edited(mut self, edited: impl Fn(&mut BodyCx<'_>) -> bool + 'a) -> Self {
        self.kept_edited = Some(Box::new(edited));
        self
    }

    /// Shows the dialog: `body` edits the value and says whether it can be accepted.
    pub fn show(self, ui: &mut Ui, mut body: impl FnMut(&mut Ui, &mut FormCx<'_, '_>, &mut V) -> bool) -> FormOutput<V> {
        let FormDialog {
            title,
            bind,
            fresh,
            open,
            ok_label,
            accent_ok,
            button_places,
            ok_key,
            ok_access_key,
            cancel_label,
            ok_hint,
            cancel_hint,
            buttons,
            ok_enabled,
            ok_reason,
            alt_resets,
            reset_button,
            initial_focus,
            outer_gesture,
            history,
            collection_body,
            closable,
            close_unchanged,
            accept_stays_open,
            enter_confirms,
            opens_on_field,
            button_place,
            footer_extra,
            footer_before_preview,
            preview,
            preview_key,
            extra_buttons,
            refuses_ok,
            shaped,
            mut answers,
            reset_with,
            edited_with,
            on_reset,
            kept_edited,
            opening,
            held: hold,
            automation_key,
        } = self;
        // A measuring run files and closes nothing: the real run that follows does.
        let measuring_run = crate::runtime::measure::active(ui.ctx());
        // The app accepted the held OK: this pass finishes it. A second pass of the frame finds the answer already taken.
        let finish = !measuring_run && hold.as_deref().is_some_and(|held| held.is_accepted());
        // The refusal and the values it refused are read before the body, which may edit the values; the notice is decided
        // after the body, in the same pass, against the values the body left. A blocking (host) refusal shows whatever the
        // values are.
        let refusal =
            hold.as_deref().and_then(|held| held.refusal().map(|(reason, refused)| (reason.clone(), refused.clone(), held.refusal_blocks())));
        let reason_cell = Rc::new(Cell::new(None::<Label>));
        let waiting = hold.as_deref().is_some_and(|held| held.is_waiting());
        let ok_enabled = ok_enabled && !waiting;
        // A held OK files its values and leaves the dialog open until the app answers.
        let accept_stays_open_button = accept_stays_open || hold.is_some();
        let env = Env::of(ui);
        let common = env.words::<CommonWords>();
        let name: Arc<str> = title.as_str().into();
        let bind = Rc::new(RefCell::new(bind));

        // A form without OK has its one closing button and the extras; Enter goes to the enabled Accept-role extra.
        let no_ok = buttons == FormButtons::Close;
        let accepting_extras: Vec<bool> = extra_buttons.iter().map(accepts_button).collect();
        let enter_extra = extra_buttons.iter().any(|button| button.role() == DialogRole::Accept && button.is_enabled());
        let close = no_ok.then(|| {
            let label = cancel_label.clone().unwrap_or_else(|| env.words::<FormDialogWords>().close.clone());
            let button = hinted(FooterButton::new(label, DialogRole::Cancel).key("cancel"), cancel_hint.as_ref());
            std::iter::once(button).chain(extra_buttons.iter().cloned()).collect::<Vec<_>>()
        });
        // `Dialog::close_unchanged` leaves only Close, so a footer with its own Reset button settles that state itself.
        let own_reset = reset_button && !no_ok;
        let mut reset = ResetFooter::new(ui, cancel_label, alt_resets)
            .extra(extra_buttons)
            .holding(hold.is_some())
            .reset_button(own_reset)
            .close_label((own_reset && close_unchanged).then(|| common.close.clone()));
        if let Some((ok, cancel)) = button_places {
            reset = reset.places(ok, cancel);
        }
        if let Some(hint) = cancel_hint {
            reset = reset.cancel_hint(hint);
        }
        let footer_pick = reset.clone();
        let mut accept = FooterButton::new(ok_label.unwrap_or_else(|| common.ok.clone()), DialogRole::Accept)
            .key(ok_key)
            .enabled(ok_enabled)
            .accented(accent_ok)
            .stays_open(accept_stays_open_button);
        if let Some(letter) = ok_access_key {
            accept = accept.access_key(letter);
        }
        accept = hinted(accept, ok_hint.as_ref());
        if let (false, Some(reason)) = (ok_enabled, &ok_reason) {
            accept = accept.disabled_reason(reason.clone());
        }
        let restored = Rc::new(RefCell::new(None::<V>));
        let restore = {
            let (bind, restored) = (Rc::clone(&bind), Rc::clone(&restored));
            let name = name.clone();
            let mut on_reset = on_reset;
            move |cx: &mut BodyCx<'_>| {
                let Some(opened) = cx.memory::<Opened<V>>().0.clone() else { return };
                let mut bind = bind.borrow_mut();
                let current = match bind.reborrow().read(cx) {
                    Some(Mixed::Same(held)) => held,
                    _ => opened.clone(),
                };
                let target = reset_with.as_ref().map_or(opened.clone(), |target| target(&current, &opened, cx));
                // The form reports what the binding's check leaves of the value, as the write below stores it; a given
                // binding stores nothing, so the check runs here for it too.
                *restored.borrow_mut() = match bind.reborrow().validity(&target) {
                    Validity::Fix(fixed) => Some(fixed),
                    Validity::Refuse(_) => None,
                    _ => Some(target.clone()),
                };
                let _ = bind.reborrow().write(cx, &EditEvent::set(Mixed::Same(current), target, name.clone(), None));
                if let Some(restore) = on_reset.as_mut() {
                    restore(cx);
                }
            }
        };
        let mut dialog = Dialog::new(title)
            .closable(closable)
            .close_unchanged(close_unchanged && !own_reset)
            .close_on_enter(enter_confirms && if no_ok { enter_extra } else { ok_enabled })
            .initial_focus(initial_focus)
            .outer_gesture(outer_gesture)
            .button_place(button_place);
        if let Some(key) = automation_key {
            dialog = dialog.automation_key(key);
        }
        dialog = match close {
            Some(close) => reset.install_close(dialog, close),
            None => reset.install(dialog, accept, restore),
        };
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        if opens_on_field {
            dialog = dialog.initial_focus(crate::runtime::focus::Initial::Field);
        }
        if collection_body {
            dialog = dialog.collection_body();
        }
        let changed = RefCell::new(None::<V>);
        let (preview_on, comparing) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        if footer_extra.is_some() || preview.is_some() {
            let (on, held, label) = (Rc::clone(&preview_on), Rc::clone(&comparing), env.words::<FormDialogWords>().preview.clone());
            let (mut extra, mut preview) = (footer_extra, preview);
            dialog = dialog.footer(move |ui, footer| {
                if footer_before_preview && let Some(extra) = extra.as_mut() {
                    extra(ui);
                }
                if let Some(owner) = preview.as_mut() {
                    let cx = footer.bar();
                    let before = match owner.as_mut().map(|bind| bind.reborrow().read(cx)) {
                        Some(Some(Mixed::Same(value))) => value,
                        Some(_) => true,
                        None => !cx.memory::<PreviewOff>().0,
                    };
                    // Only the top modal owns the chord. A measuring pass must never toggle a second time.
                    let shortcut = preview_key.is_some_and(|(_, chord)| {
                        if !crate::runtime::overlay::drawing_top_modal(ui.ctx())
                            || !crate::runtime::overlay::open_popups(ui.ctx()).is_empty()
                            || crate::runtime::measure::active(ui.ctx())
                            || ui.is_sizing_pass()
                        {
                            return false;
                        }
                        let owner = cx.key("preview-access-key");
                        crate::runtime::keys::capture(ui.ctx(), owner, chord);
                        crate::runtime::keys::take_claimed(ui.ctx(), owner, chord)
                    });
                    // A given binding reports a proposal to the caller, which has yet to accept it.
                    let given = owner.as_mut().is_some_and(|bind| bind.reborrow().is_given());
                    let mut apply = |before, value| apply_preview(cx, owner.as_mut(), before, value, label.as_str());
                    let effective = if shortcut { apply(before, !before) } else { before };
                    if !given && effective != before {
                        let words = Env::of(ui).words::<FormDialogWords>();
                        let message = if effective { &words.preview_on } else { &words.preview_off };
                        crate::runtime::access::announce(ui.ctx(), message.as_str(), crate::runtime::access::Politeness::Polite);
                    }
                    let mut value = effective;
                    let mut show_checkbox = |ui: &mut Ui| {
                        let mut checkbox = Checkbox::new(Bind::bound(&mut value)).label(label.clone());
                        if let Some((letter, _)) = preview_key {
                            checkbox = checkbox.access_key(letter);
                        }
                        checkbox.show(ui)
                    };
                    let shown = match preview_key {
                        Some((_, chord)) => {
                            Row::new()
                                .show(ui, |ui, _| {
                                    let shown = show_checkbox(ui);
                                    // A separate native chord keeps Preview's translated accessible name intact.
                                    Kbd::chord(chord).show(ui);
                                    shown
                                })
                                .inner
                        }
                        None => Some(show_checkbox(ui)),
                    };
                    if value != effective {
                        value = apply(effective, value);
                    }
                    on.set(value);
                    // The box toggles at the release: while it is held it still shows its value.
                    held.set(value && shown.as_ref().is_some_and(|shown| pressed(&shown.response)));
                }
                if !footer_before_preview && let Some(extra) = extra.as_mut() {
                    extra(ui);
                }
            });
        }
        if let Some(refuses) = refuses_ok.clone() {
            dialog = dialog.close_guard(move |button, _| !(refuses.get() && accepts_button(button)));
        }
        if let Some(shape) = shaped {
            dialog = shape(dialog);
        }
        if hold.is_some() {
            let reason = Rc::clone(&reason_cell);
            dialog = dialog.refusal(move || reason.take());
        }

        let work = RefCell::new(None::<V>);
        let requests = RefCell::new(HostRequests::new());
        let accepts = Cell::new(ok_enabled);
        let body_pick = Cell::new(false);
        let shown = dialog.show(ui, |ui, cx| {
            // A measuring run sees no answers and no opening pass: the real run that follows still has both. The dialog
            // measures its body in a run of its own too (a re-layout under a child dialog), inside a real run of the form.
            let measuring = measuring_run || crate::runtime::measure::active(ui.ctx());
            let first = cx.appeared() && !measuring;
            let mut held = bind.borrow_mut();
            let before = match held.reborrow().read(cx) {
                Some(Mixed::Same(value)) if !(fresh && first) => value,
                _ => V::default(),
            };
            let mut values = before.clone();
            let mut steps = (history && !measuring).then(|| std::mem::take(&mut cx.memory::<History<V>>().0).filter(|_| !first)).flatten();
            if history && !measuring {
                let can = |steps: &Option<EditHistory<V>>| steps.as_ref().map_or((false, false), |steps| (steps.can_undo(), steps.can_redo()));
                while let Some(step) = cx.take_step(can(&steps).0, can(&steps).1) {
                    if let Some(steps) = steps.as_mut() {
                        crate::runtime::edit::cancel_all(ui.ctx(), CancelReason::UndoDuringGesture);
                        if steps.step(&mut values, step) {
                            let revision = cx.memory::<HistoryRevision>();
                            revision.0 = revision.0.wrapping_add(1);
                        }
                    }
                }
            }
            let history_revision = if history { *cx.memory::<HistoryRevision>() } else { HistoryRevision::default() };
            let (ok, running, activated) = {
                let mut requests = requests.borrow_mut();
                let mut form = FormCx {
                    cx: &mut *cx,
                    first,
                    answers: if measuring { Vec::new() } else { std::mem::take(&mut answers) },
                    requests: &mut requests,
                    accept: false,
                };
                let ctx = ui.ctx().clone();
                let (ok, running) = crate::runtime::edit::watch_gestures(&ctx, || {
                    with_env(
                        ui,
                        |scope| {
                            scope.values.set(history_revision);
                        },
                        |ui| body(ui, &mut form, &mut values),
                    )
                });
                (ok, running, form.accept && !measuring && !no_ok)
            };
            match &opening {
                Some(opening) if !measuring => cx.memory::<Opened<V>>().0 = Some(opening.clone()),
                None if first => cx.memory::<Opened<V>>().0 = Some(values.clone()),
                _ => {}
            }
            if history && !measuring {
                let mut steps = steps.unwrap_or_else(|| EditHistory::new(&values));
                // Use the history's settled value: `before` can be an intermediate drag value
                // because a change becomes a step only after its gesture has ended.
                if !running {
                    steps.record(&EditEvent::set(Mixed::Mixed, values.clone(), name.clone(), None));
                }
                cx.memory::<History<V>>().0 = Some(steps);
            }
            let can_accept = ok && ok_enabled;
            accepts.set(can_accept);
            // The body's activation presses OK: a press that stays open is reported as the button's pick (and filed when
            // held, below); otherwise it closes with the value.
            if activated && can_accept {
                if accept_stays_open_button {
                    body_pick.set(true);
                } else {
                    cx.request_close_as(CloseReason::Activated);
                }
            }
            // The owner's closure takes `cx` as well, so only it needs a copy of the opening values.
            let differs = match edited_with.as_ref() {
                Some(edited) => {
                    let opened = cx.memory::<Opened<V>>().0.clone();
                    opened.is_some_and(|opened| edited(&values, &opened, cx))
                }
                None => cx.memory::<Opened<V>>().0.as_ref().is_some_and(|opened| *opened != values),
            };
            let edited = differs || (!measuring && kept_edited.as_ref().is_some_and(|edited| edited(cx)));
            ResetFooter::report(cx, edited, can_accept);
            if values != before || first {
                let _ = held.reborrow().write(cx, &EditEvent::set(Mixed::Same(before.clone()), values.clone(), name.clone(), None));
                *changed.borrow_mut() = Some(values.clone());
            }
            if let Some((reason, refused, blocks)) = &refusal
                && (*blocks || *refused == values)
            {
                reason_cell.set(Some(reason.clone()));
            }
            if finish && !accept_stays_open {
                cx.request_close_as(CloseReason::Activated);
            }
            *work.borrow_mut() = Some(values);
        });

        let DialogOutput { response, closed, picked } = shown.output;
        // Without OK the dialog's buttons start at Close, which keeps index 1, and the extras keep theirs from 2.
        let picked = if no_ok { picked.map(|at| at + 1) } else { picked.or(body_pick.get().then_some(0)) };
        let accepting_extra = match footer_pick.pick(picked) {
            Some(ResetPick::Extra(at)) => accepting_extras.get(at).copied().unwrap_or(false),
            _ => false,
        };
        let accepting_pick = picked == Some(0) || accepting_extra;
        // A replacing close guard (`shaped`) that lets the pick close the dialog decides: the pick answers with the
        // values, and no refusal is reported for a dialog that is gone.
        let ok_refused = accepting_pick && closed.is_none() && refuses_ok.is_some_and(|refuses| refuses.get());
        if ok_refused {
            accepts.set(false);
        }
        let mut accepted = match closed {
            Some(CloseReason::Enter | CloseReason::Activated) if accepts.get() && hold.is_none() && (!no_ok || accepting_extra) => {
                work.borrow().clone()
            }
            _ => None,
        };
        if let Some(held) = hold {
            let values = work.into_inner();
            // A blocking refusal ends only when the host withdraws it.
            if let (Some((_, refused)), Some(values)) = (held.refusal(), values.as_ref())
                && refused != values
                && !held.refusal_blocks()
            {
                held.clear_refusal();
            }
            // dialog/frame.rs forwards FooterBar's per-pass pick, so a second pass files no additional answer.
            if let (false, true, true, Some(values)) = (measuring_run, accepts.get(), accepting_pick, values.as_ref())
                && !held.is_waiting()
            {
                held.file(values.clone());
            }
            if finish && (accept_stays_open || closed == Some(CloseReason::Activated)) {
                accepted = held.finish();
            }
        }
        FormOutput {
            response,
            closed,
            picked,
            ok_refused,
            accepted,
            value: restored.take().or(changed.take()),
            requests: requests.into_inner(),
            preview_on: preview_on.get(),
            comparing: comparing.get(),
        }
    }
}
