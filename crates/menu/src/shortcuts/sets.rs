//! The set row: the set picker, then New Set…, Rename…, Delete, Save, Revert Set, Export, Import…
//! and Summarize… as scoped commands in a bar that overflows into a menu. New Set… and Rename…
//! open an inline form under the row.

use craft_keymap::profiles::{Profiles, set_name};
use craft_ui::bars::{BarItem, BarItems, ItemDisplay};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, CommandSet, Entry, Props as _, Show as _, ShowContainer as _, Trigger, WrapWidth, clicked};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::Menu;
use craft_ui::pickers::Select;
use craft_ui::runtime::commands::{CommandState, Commands as _};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::text::TextField;
use egui::Ui;

use super::state::{DialogState, Env, SetForm, SetFormKind, SetTarget};

/// The set row's actions. They belong to the dialog that shows them: a chord or the palette reaches the dialog
/// that holds key focus. The dialog is a modal layer, so they fire while a dialog is open (`in_dialogs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "shortcutSets", scope = "dialog.shortcuts")]
pub(crate) enum SetCommand {
    /// Opens the New Set form.
    #[command(label = "New Set…", modal = "in_dialogs")]
    New,
    /// Opens the Rename form.
    #[command(label = "Rename…", modal = "in_dialogs")]
    Rename,
    /// Asks to delete the active set.
    #[command(label = "Delete", modal = "in_dialogs")]
    Delete,
    /// Stores the edits in the active set; on a built-in, asks for the name of a new set to hold them.
    #[command(label = "Save", modal = "in_dialogs")]
    Save,
    /// Puts the active set's stored shortcuts back.
    #[command(label = "Revert Set", modal = "in_dialogs")]
    Revert,
    /// Exports the active set as craft-keymap JSON.
    #[command(label = "Export", modal = "in_dialogs")]
    Export,
    /// Asks the app for a set file.
    #[command(label = "Import…", modal = "in_dialogs")]
    Import,
    /// Summarizes the shortcuts.
    #[command(label = "Summarize…", modal = "in_dialogs")]
    Summarize,
}

/// Drawn above the header when the app passes sets and the dialog is editable.
pub(crate) fn show(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState) {
    if !env.options.editable || env.sets.is_none() {
        return;
    }
    // The row and its form are the instance of the set scope: the dialog itself keeps the scope of the edit commands.
    Stack::new().command_scope(SetCommand::SCOPE).show(ui, |ui, cx| contents(ui, cx, env, state));
}

/// The labels shown in a picker must distinguish the stored keys, including a set whose name
/// shadows a newly added built-in. On a collision prefer the stored names; the Based on picker's
/// additional Current shortcuts choice reserves a label of its own.
pub(crate) fn picker_labels(env: &Env<'_>, names: &[String], reserved: Option<&str>) -> Vec<(String, String)> {
    let mut unique = std::collections::BTreeSet::new();
    let labels: Vec<_> = names.iter().filter(|name| unique.insert(name.as_str())).map(|name| (name, env.set_label(name))).collect();
    labels
        .iter()
        .map(|(name, label)| {
            let collision = reserved == Some(label.as_str())
                || labels.iter().any(|(other, shown)| *other != *name && (shown == label || other.as_str() == label));
            let mut shown = if collision { (*name).clone() } else { label.clone() };
            if reserved == Some(shown.as_str()) {
                // There are at most two occupied strings per set, so one of these candidates is free.
                shown = (2..=labels.len().saturating_mul(2).saturating_add(2))
                    .map(|n| format!("{name} ({n})"))
                    .find(|candidate| !labels.iter().any(|(key, label)| key.as_str() == candidate || label == candidate))
                    .unwrap_or(shown);
            }
            ((*name).clone(), shown)
        })
        .collect()
}

fn contents(ui: &mut Ui, cx: &mut BodyCx<'_>, env: &mut Env<'_>, state: &mut DialogState) {
    let Some((p, b)) = env.sets.as_ref() else { return };
    let names = p.names(b);
    let active = p.active_name(b).to_string();
    let builtin = Profiles::is_builtin(&active, b);
    let modified = DialogState::is_modified(env);
    let idle = !state.modal();
    let formats = !env.options.export_formats.is_empty();
    publish(cx, env, idle, builtin, modified, formats);

    let words = env.text.words();
    let set_label = words.set.as_str().to_owned();
    // The name New Set… and Save on a built-in's edits suggest: "<set> Copy", the set as the row shows it (#14329).
    let labels = picker_labels(env, &names, None);
    let active_label = labels.iter().find(|(name, _)| name == &active).map_or_else(|| env.set_label(&active), |(_, label)| label.clone());
    let shown = if modified { words.set_modified.fill(&[("set", active_label.as_str())]) } else { active_label };
    let copy_name = words.set_copy.fill(&[("set", shown.as_str())]);
    let entries: Vec<Entry<String>> = labels.into_iter().map(|(name, label)| Entry::new(name, label)).collect();
    let mut picked = active.clone();
    let mut export_pick = None;
    Row::new().enabled(idle).show(ui, |ui, _| {
        Text::new(set_label.clone()).show(ui);
        Select::new(set_label.clone(), Bind::bound(&mut picked), &entries).show(ui);
        if modified {
            Text::new(words.modified.as_str().to_owned()).show(ui);
        }
        BarItems::new(items(env, formats)).show(ui);
        if formats {
            export_pick = export_menu(ui, env);
        }
    });
    if picked != active {
        state.set_form = None;
        state.switch_set(env, &picked);
    }
    if let Some(at) = export_pick {
        match at.checked_sub(1).and_then(|i| env.options.export_formats.get(i)) {
            Some(format) => state.export_as(env, format.id),
            None => state.export_set(env),
        }
    }
    let new_form = |saves| SetForm { kind: SetFormKind::New { based_on: None, gone: false, saves }, name: copy_name.clone(), focus: true };
    while let Some((command, _)) = cx.take_command::<SetCommand>() {
        match command {
            SetCommand::New => state.set_form = Some(new_form(false)),
            // Save on a built-in asks for the name of a new set to hold the edits, as New Set… does; the built-in stays.
            SetCommand::Save if builtin => state.set_form = Some(new_form(true)),
            SetCommand::Rename => {
                let kind = SetFormKind::Rename { from: active.clone(), gone: false };
                state.set_form = Some(SetForm { kind, name: active.clone(), focus: true });
            }
            SetCommand::Delete => state.ask_delete_set(env),
            SetCommand::Save => state.save_set(env),
            SetCommand::Revert => state.revert_set(env),
            SetCommand::Export => state.export_set(env),
            SetCommand::Import => state.request_import(env),
            SetCommand::Summarize => state.summarize(env),
        }
    }
    form(ui, env, state, idle, &names);
}

/// Publishes the label and the enabled state of each action for this pass.
fn publish(cx: &mut BodyCx<'_>, env: &Env<'_>, idle: bool, builtin: bool, modified: bool, formats: bool) {
    let words = env.text.words();
    let export = if formats { words.export.as_str() } else { words.export_more.as_str() };
    let rows = [
        (SetCommand::New, words.new_set_more.as_str(), idle),
        (SetCommand::Rename, words.rename_more.as_str(), idle && !builtin),
        (SetCommand::Delete, words.delete.as_str(), idle && !builtin),
        (SetCommand::Save, words.save.as_str(), idle && modified),
        (SetCommand::Revert, words.revert_set.as_str(), idle && modified),
        (SetCommand::Export, export, idle),
        (SetCommand::Import, words.import_more.as_str(), idle),
        (SetCommand::Summarize, words.summarize_more.as_str(), idle && env.options.summary),
    ];
    for (command, title, enabled) in rows {
        cx.publish(command, CommandState::new().enabled(enabled).title(title));
    }
}

/// The strip's items. An app that writes other formats gets its own Export menu in place of the Export item.
fn items(env: &Env<'_>, formats: bool) -> Vec<BarItem> {
    // The file and delete items are keyed under the dialog by what they do (`<key>.import`), as the apps name them.
    let item = |command: SetCommand| {
        let item = BarItem::new(command).display(ItemDisplay::Button);
        let part = match command {
            SetCommand::Delete => Some("delete"),
            SetCommand::Export => Some("export"),
            SetCommand::Import => Some("import"),
            _ => None,
        };
        match part.and_then(|part| env.part_key(part)) {
            Some(key) => item.automation_key(key),
            None => item,
        }
    };
    let mut items = vec![item(SetCommand::New), item(SetCommand::Rename), item(SetCommand::Delete), item(SetCommand::Save), item(SetCommand::Revert)];
    if !formats {
        items.push(item(SetCommand::Export));
    }
    items.push(item(SetCommand::Import));
    if env.options.summary {
        items.push(item(SetCommand::Summarize));
    }
    items
}

/// The Export menu of an app that writes other formats: craft-keymap JSON first, then the app's. The pick is 0 for
/// the JSON and the format's position plus one for the others.
fn export_menu(ui: &mut Ui, env: &Env<'_>) -> Option<usize> {
    let words = env.text.words();
    let opener = Button::new(words.export.as_str().to_owned()).show(ui);
    let mut entries = vec![Entry::new(0usize, words.keyboard_shortcuts_json.as_str().to_owned())];
    entries.extend(env.options.export_formats.iter().enumerate().map(|(i, f)| Entry::new(i + 1, f.label)));
    Menu::new(words.export.as_str().to_owned()).values().opened_by(&opener, Trigger::Click).pick(ui, &entries).picked
}

/// New Set… (Name, Based on) or Rename… (Name), under the set row.
fn form(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState, idle: bool, names: &[String]) {
    let Some(mut form) = state.set_form.clone() else { return };
    let words = env.text.words();
    let name_label = words.name.as_str().to_owned();
    let (mut submit, mut cancel) = (false, false);
    let ok = match form.kind {
        SetFormKind::New { .. } => words.create.as_str().to_owned(),
        SetFormKind::Rename { .. } => words.rename.as_str().to_owned(),
    };
    let current = words.current_shortcuts_heading.as_str().to_owned();
    let based_label = words.based_on.as_str().to_owned();
    let cancel_label = words.cancel.as_str().to_owned();
    Row::new().wrap(true).wrap_width(WrapWidth::Room).enabled(idle).show(ui, |ui, _| {
        Text::new(name_label.clone()).show(ui);
        let field = TextField::new(name_label.clone(), Bind::bound(&mut form.name)).show(ui);
        if std::mem::take(&mut form.focus) {
            focus::request(ui.ctx(), FocusTarget::Id(field.response.id));
        }
        submit |= field.submitted;
        cancel |= field.escaped;
        if let SetFormKind::New { based_on, gone, .. } = &mut form.kind {
            Text::new(based_label.clone()).show(ui);
            let mut entries = vec![Entry::new(None, current.clone())];
            entries.extend(
                picker_labels(env, names, Some(&current)).into_iter().map(|(name, label)| Entry::new(Some(SetTarget::new(env, name)), label)),
            );
            let previous = based_on.clone();
            Select::new(based_label.clone(), Bind::bound(based_on), &entries).show(ui);
            if *based_on != previous {
                *gone = false;
            }
        }
        let valid = set_name(&form.name).is_some();
        submit |= clicked(&Button::new(ok.clone()).enabled(valid).show(ui));
        cancel |= clicked(&Button::new(cancel_label.clone()).show(ui));
    });
    if cancel {
        state.set_form = None;
        return;
    }
    state.set_form = Some(form.clone());
    if !submit || set_name(&form.name).is_none() {
        return;
    }
    state.message = None;
    match &form.kind {
        SetFormKind::New { based_on, gone, saves } => state.new_set(env, &form.name, based_on.as_ref(), *gone, *saves),
        SetFormKind::Rename { .. } => state.rename_set(env, &form.name),
    }
    // A refused name keeps the form open for another try, as the action left it.
    if !state.message.as_ref().is_some_and(|m| m.refused) {
        state.set_form = None;
    }
}
