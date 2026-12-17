//! `ui.dialog.set`, `ui.dialog.confirm` and `ui.dialog.cancel` on an app's [`DialogHost`], for every dialog type.
//!
//! The app's method table hands these methods to [`dialog_method`], or to [`dialog_reply`] for a reply that waits
//! for the app's answer to a held OK, and lists [`inspect`] under `ui.inspect`'s `dialogs`. A dialog is named by the
//! `id` `inspect` lists, or `"top"` for the top one; its fields are its
//! [`StackDialog::json_fields`](craft_ui::dialog::StackDialog::json_fields). Opening a dialog (`ui.dialog.open`) and
//! running the command its answer is for stay the app's: an answer waits for the app's `DialogHost::take` as a
//! click's would.

use craft_ui::dialog::{DialogHost, DialogId, HeldOk, Opening, StandardPrompt};
use egui::Context;
use serde_json::{Value, json};

use crate::control::Reply;
use crate::protocol::Params;

/// The most `fields` one `ui.dialog.set` call takes.
pub const MAX_DIALOG_FIELDS: usize = 256;

/// The open dialogs, one row per id in stack order, the top one last, matching what `"top"` names:
/// `{id, parent, key, fields}`, `null` for a missing parent, key or fields. Each row uses the first open dialog with
/// that id, as the by-id methods do. Ids are 64-bit hashes, so they are listed as decimal strings, which every JSON
/// reader keeps exact. The list omits openings that the next host pass closes with an accepted answer and their
/// descendants ([`open_ids`]).
pub fn inspect(host: &DialogHost) -> Value {
    let dialogs = host.open_dialogs();
    open_ids(host)
        .into_iter()
        .filter_map(|id| dialogs.iter().find(|dialog| dialog.id == id))
        .map(|dialog| {
            json!({
                "id": dialog.id.value().to_string(),
                "parent": dialog.parent.map(|id| id.value().to_string()),
                "key": dialog.key,
                "fields": dialog.fields,
            })
        })
        .collect()
}

/// Lists the ids that `ui.dialog.*` can reach in stack order, with the top one last. The methods address the first
/// opening of each id. The list omits openings that the next [`DialogHost::run`] finishes with an accepted answer or
/// cancels when an ancestor finishes.
pub fn open_ids(host: &DialogHost) -> Vec<DialogId> {
    let dialogs = host.openings();
    let closing = closing(&dialogs);
    // The by-id methods reach the first open dialog of an id.
    host.stack().ids().filter(|&id| dialogs.iter().find(|dialog| dialog.id == id).is_some_and(|first| !closing.contains(&first.serial))).collect()
}

/// Collects the serials of the openings that finish with an accepted answer and their descendants.
fn closing(dialogs: &[Opening]) -> Vec<u64> {
    let accepted = dialogs.iter().filter(|dialog| dialog.finishes_accepted).map(|dialog| dialog.serial).collect();
    with_dialogs_over(dialogs, accepted)
}

/// `serials` and the serials of every dialog opened over one of them, by the opening each child was opened from, so a
/// dialog that shares an id with another goes with its own parent.
fn with_dialogs_over(dialogs: &[Opening], mut serials: Vec<u64>) -> Vec<u64> {
    // A child opened before its parent is listed before it, so the pass repeats until no dialog joins.
    loop {
        let before = serials.len();
        for dialog in dialogs {
            if !serials.contains(&dialog.serial) && dialog.parent_serial.is_some_and(|parent| serials.contains(&parent)) {
                serials.push(dialog.serial);
            }
        }
        if serials.len() == before {
            return serials;
        }
    }
}

/// Checks whether a descendant of the first opening of `id` is set to close on the next host pass.
/// The host finishes accepted answers in `show` or through confirm and cancels their descendants.
/// [`dialog_method`] uses this check before confirming or canceling `id`.
pub fn closing_over(host: &DialogHost, id: DialogId) -> bool {
    let dialogs = host.openings();
    let Some(first) = dialogs.iter().find(|dialog| dialog.id == id) else { return false };
    let closing = closing(&dialogs);
    with_dialogs_over(&dialogs, vec![first.serial]).into_iter().any(|over| over != first.serial && closing.contains(&over))
}

/// Runs a `ui.dialog.*` method on `host`; `None` when `method` is not one of them.
///
/// - `ui.dialog.set {dialog, field, value}` sets one field ([`DialogHost::set_json_field`]); `{dialog, fields: [{field,
///   value?}]}` sets a list of at most [`MAX_DIALOG_FIELDS`], all or none ([`DialogHost::set_json_fields`]).
/// - `ui.dialog.confirm {dialog, choice?}` answers OK, as the default button would, after setting the `choice` field
///   when one is given (which button of a prompt). A dialog that holds its OK files it for the app, which answers it;
///   a second confirm while that answer waits is refused.
/// - `ui.dialog.cancel {dialog}` closes the dialog as Escape would: a standard prompt with a button for its Escape
///   answer gives that answer, with its tag; any other dialog closes with its children with Cancel.
///
/// The method refuses a confirm or cancel while the next host pass is set to close a descendant with an accepted answer.
pub fn dialog_method(host: &mut DialogHost, ctx: &Context, method: &str, params: &Value) -> Option<Result<Value, String>> {
    let fields: &[&str] = match method {
        "ui.dialog.set" => &["dialog", "field", "value", "fields"],
        "ui.dialog.confirm" => &["dialog", "choice"],
        "ui.dialog.cancel" => &["dialog"],
        _ => return None,
    };
    Some(run(host, ctx, method, params, fields))
}

/// [`dialog_method`] as the [`Reply`] the app hands to [`ControlChannel::settle`](crate::ControlChannel::settle): a
/// `ui.dialog.confirm` that files a dialog's held OK for the app replies once the app answers it
/// ([`Reply::AfterHeldOk`], answered by [`ControlChannel::poll_held`](crate::ControlChannel::poll_held)), so a refusal
/// reaches the caller as the reply's error, in its reason's English text. Every other call replies at once.
pub fn dialog_reply(host: &mut DialogHost, ctx: &Context, method: &str, params: &Value) -> Option<Reply> {
    // The dialog is named before the call: a confirm that closes it may leave another dialog on top.
    let named = dialog_id(host, params).ok();
    // A refusal this confirm replaces still answers the confirms it refused.
    let refused = match named.and_then(|id| host.held_state(id)) {
        Some(HeldOk::Refused(reason)) => Some(reason.as_str().to_owned()),
        _ => None,
    };
    let result = dialog_method(host, ctx, method, params)?;
    let held = named.filter(|_| method == "ui.dialog.confirm" && result.is_ok()).and_then(|id| {
        let (open, state) = host.held_state_with_open_serial(id)?;
        matches!(state, Some(HeldOk::Waiting)).then_some((id, open))
    });
    Some(match held {
        Some((dialog, open)) => Reply::AfterHeldOk { dialog, open, refused },
        None => Reply::from_result(result),
    })
}

fn run(host: &mut DialogHost, ctx: &Context, method: &str, params: &Value, fields: &[&str]) -> Result<Value, String> {
    let params = Params(params).only(None, fields)?;
    let read = Params(&params);
    let id = dialog_id(host, &params)?;
    // A confirm waits for the dialog over it to close, and a cancel would close that dialog with Cancel in place of
    // the answer the app accepted.
    if method != "ui.dialog.set" && closing_over(host, id) {
        return Err("a dialog over it closes with the app's accepted answer at the next pass".to_owned());
    }
    match method {
        "ui.dialog.set" => match params.get("fields") {
            Some(list) => {
                if params.get("field").is_some() || params.get("value").is_some() {
                    return Err("`fields` takes the place of `field` and `value`".to_owned());
                }
                host.set_json_fields(ctx, id, &field_list(list)?)?;
            }
            None => {
                let field = read.str_field("field")?.ok_or("missing `field`")?;
                host.set_json_field(ctx, id, field, params.get("value").cloned().unwrap_or(Value::Null))?;
            }
        },
        "ui.dialog.confirm" => {
            // A second OK while the first waits files nothing, as the disabled button shows.
            if host.held_state(id) == Some(HeldOk::Waiting) {
                return Err("the dialog's OK waits for the app's answer to an earlier OK".to_owned());
            }
            if let Some(choice) = params.get("choice") {
                host.set_json_field(ctx, id, "choice", choice.clone())?;
            }
            // A held OK is filed for the app, which answers it: OK was taken, not refused.
            if !host.confirm_by_id(ctx, id) && host.held_state(id) != Some(HeldOk::Waiting) {
                return Err(
                    "the dialog refuses OK: it is disabled, its answer has no enabled button, or the dialog has no programmatic OK".to_owned()
                );
            }
        }
        _ => {
            // A prompt's Escape is an answer the app reads with the prompt's tag, so it goes through the prompt's
            // own OK path rather than the host's outside close.
            let escape = host.get_dyn_mut(id).and_then(|dialog| dialog.downcast_mut::<StandardPrompt>()).and_then(|prompt| {
                let choice = prompt.escape_choice()?;
                prompt.set_choice(choice);
                Some(choice)
            });
            if escape.is_none() || !host.confirm_by_id(ctx, id) {
                host.cancel_by_id(ctx, id);
            }
        }
    }
    Ok(Value::Null)
}

/// The `(field, value)` pairs of a `fields` list, checked whole before anything is set; a missing `value` is `null`.
fn field_list(list: &Value) -> Result<Vec<(String, Value)>, String> {
    let items = list.as_array().ok_or("`fields` is not a list")?;
    if items.len() > MAX_DIALOG_FIELDS {
        return Err(format!("`fields` holds {} items; at most {MAX_DIALOG_FIELDS}", items.len()));
    }
    items
        .iter()
        .map(|item| {
            let field = item.get("field").and_then(Value::as_str).ok_or("an item of `fields` has no string `field`")?;
            Ok((field.to_owned(), item.get("value").cloned().unwrap_or(Value::Null)))
        })
        .collect()
}

/// The open dialog `params.dialog` names: the id `inspect` lists, as a decimal string or a number, or `"top"` for the
/// top dialog of the stack. A dialog [`open_ids`] leaves out is not open to these methods.
pub fn dialog_id(host: &DialogHost, params: &Value) -> Result<DialogId, String> {
    let params = Params(params);
    let open = open_ids(host);
    let value = match params.0.get("dialog") {
        Some(Value::String(id)) if id == "top" => return open.last().copied().ok_or_else(|| "no hosted dialog is open".to_owned()),
        Some(Value::String(id)) => id.parse().map_err(|_| format!("`dialog` {id:?} is not an id `ui.inspect` lists"))?,
        _ => params.uint_field("dialog")?.ok_or("missing `dialog`")?,
    };
    open.into_iter().find(|id| id.value() == value).ok_or_else(|| format!("no dialog {value}"))
}
