//! `NamedPresetRow`: a preset picker with a name prompt and the commands New, Rename, Delete and the file entries, as
//! buttons, icon buttons or one menu.
//!
//! The host keeps the library and performs every event the row reports. New and Rename open the prompt: Enter or OK
//! commits the name, Escape or Cancel closes it, and a name the host refuses shows its message under the field and
//! keeps the prompt open. An Escape in the prompt is the prompt's alone: a dialog around the row stays open. The keys
//! of one pass count in the order they were pressed: an Enter before an Escape commits the name, and one after it commits
//! nothing.
//!
//! An Escape that closes the prompt gives the focus back to the control that opened it where a dialog, a popup or a menu
//! surrounds the row, at any depth; anywhere else nothing has the focus then, so in a panel the next keys are the
//! window's (`RootEnv::escape_leaves_fields`).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::event::PresetEvent;
use super::files::{PresetFileRequest, PresetFiles};
use super::model::{PresetError, PresetRow};
use super::panel_menu::PresetCommands;
use super::picker::PresetPicker;
use super::words::PresetWords;
use crate::buttons::{Button, IconButton};
use crate::contract::{
    Bind, BodyCx, FieldLayout, MemoKey, MemoProps, Outcome, Props as _, Remember as _, Show as _, ShowContainer as _, Trigger, Validity, clicked,
};
use crate::display::Divider;
use crate::form::Field;
use crate::layout_components::Row;
use crate::list::RowTest;
use crate::menu::{Menu, MenuItem};
use crate::runtime::access::part_key;
use crate::runtime::commands::{CommandSet as _, CommandState, Commands as _, FireSource};
use crate::runtime::env::{Env, Label, Message};
use crate::runtime::focus::{self, FocusTarget};
use crate::runtime::keys;
use crate::runtime::words::CommonWords;
use crate::text::TextField;
use craft_behavior::{IconId, Value};
use craft_theme::Variant;
use egui::{Id, Key, Response, Ui};
use std::hash::Hash;
use std::sync::Arc;

/// The commands of a row, run on the row that holds the focus: its menu rows, its buttons and the chords the keymap
/// binds (F2 renames). The row reports each as the event of the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::CommandSet)]
#[command(prefix = "namedPreset", scope = "namedPreset")]
#[non_exhaustive]
pub enum NamedPresetCommands {
    /// Ask for a name and make a preset of the current settings.
    #[command(label = "New…")]
    New,
    /// Ask for a new name of the current preset.
    #[command(label = "Rename…", default = "F2")]
    Rename,
    /// Delete the current preset.
    #[command(label = "Delete")]
    Delete,
}

/// How a [`NamedPresetRow`]'s picker names a built-in preset. An app sets it once at its root (`RootEnv::values`).
/// Either way a built-in preset cannot be renamed or deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum BuiltInMark {
    /// "(built-in)" after its name.
    #[default]
    Tagged,
    /// Its name alone, as a user preset's: FilmCraft's preset menus.
    Untagged,
}

/// The order of a [`NamedPresetRow`]'s icon buttons ([`NamedPresetStyle::Icons`]). An app sets it once at its root
/// (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum NamedPresetIconOrder {
    /// Save as New and Delete, then the file entries.
    #[default]
    Standard,
    /// Save as New, the file entries, then Delete at the end: FilmCraft's Label Color Presets row, as production
    /// ordered it.
    DeleteLast,
}

/// How a [`NamedPresetRow`] lays out its commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NamedPresetStyle {
    /// Buttons after the picker: the file entries, then New…. Rename… and Delete are the picker's context menu
    /// (Photoshop's Contour Editor).
    #[default]
    Buttons,
    /// One "Manage presets" button with a menu: Save as New Preset…, Rename…, Delete, then the file entries
    /// (Illustrator's Image Trace).
    Menu,
    /// After the picker, icon buttons Save and Delete (Delete disabled for a built-in preset or no row), then the file
    /// entries as icon buttons, each named by its command (the tooltip says Load…, Save…); the name prompt
    /// sits inline under the row and Rename is on the context menu.
    Icons,
}

/// A host's check of a typed preset name, as a closure: why it refuses the name, `None` when it accepts it.
pub type NameRefuses<'a> = dyn Fn(&str) -> Option<PresetError> + 'a;

/// Whether a name may be used: the host's answer for a typed name.
pub struct NameCheck<'a>(Box<dyn NameChecker + 'a>);

impl<'a> NameCheck<'a> {
    /// The check `check`, reading `inputs` (the names already taken, as [`PresetNames`](super::PresetNames)). The
    /// inputs are props and `check` is a `fn`, which captures nothing, as a binding's `check_with` takes them, so a
    /// memoized view that holds the row sees every input of the check.
    pub fn new<I: MemoProps + 'a>(inputs: I, check: fn(&I, &str) -> Option<PresetError>) -> Self {
        NameCheck(Box::new(WithInputs { inputs, check }))
    }

    /// The host's `check`, a closure: a memoized view that holds it runs every pass, as no key can follow what the
    /// closure reads.
    pub fn of_host(check: &'a NameRefuses<'a>) -> Self {
        NameCheck::new(HostCheck(check), |host, name| (host.0)(name))
    }

    /// The refusal of `name`, `None` when the host accepts it; the preset editor of the PDF dialog asks it for its own
    /// name field.
    pub fn refuses(&self, name: &str) -> Option<PresetError> {
        self.0.refuses(name)
    }
}

/// By its inputs and its `fn`, walked only when a memoized view takes the key.
impl MemoProps for NameCheck<'_> {
    fn key(&self, key: &mut MemoKey) {
        self.0.key(key);
    }
}

/// The inputs of [`NameCheck::of_host`].
#[derive(MemoProps)]
#[memo_props(every_pass = "the host's name check is a closure, whose answers no key can follow")]
struct HostCheck<'a>(&'a NameRefuses<'a>);

/// A name check: its answer, and the key of its inputs and `fn`.
trait NameChecker {
    fn refuses(&self, name: &str) -> Option<PresetError>;
    fn key(&self, key: &mut MemoKey);
}

struct WithInputs<I> {
    inputs: I,
    check: fn(&I, &str) -> Option<PresetError>,
}

impl<I: MemoProps> NameChecker for WithInputs<I> {
    fn refuses(&self, name: &str) -> Option<PresetError> {
        (self.check)(&self.inputs, name)
    }

    fn key(&self, key: &mut MemoKey) {
        self.inputs.key(key);
        key.write(&(self.check as usize).to_le_bytes());
    }
}

/// What a preset name field checks a typed name against: the host's check, the suggestion an empty field stands for, the
/// name of the preset being renamed and the messages. A field takes it as the inputs of its binding's check
/// (`Bind::check_with`).
#[derive(MemoProps)]
pub struct Naming<'n, 'c> {
    check_name: Option<&'n NameCheck<'c>>,
    fallback: Option<&'n str>,
    own: Option<&'n str>,
    taken: &'n Label,
    invalid: &'n Label,
}

impl<'n, 'c> Naming<'n, 'c> {
    /// A new name checked by `check_name`, refused with `taken` or `invalid`.
    pub fn new(check_name: Option<&'n NameCheck<'c>>, taken: &'n Label, invalid: &'n Label) -> Self {
        Naming { check_name, fallback: None, own: None, taken, invalid }
    }

    /// Why `name` cannot be used, as the field shows it; an empty name is not refused here.
    pub fn problem(&self, name: &str) -> Option<Label> {
        let own = self.own.is_some_and(|label| label.to_lowercase() == name.to_lowercase());
        if name.is_empty() || own {
            return None;
        }
        let error = self.check_name?.refuses(name)?;
        Some(match error {
            PresetError::NameTaken => self.taken.clone(),
            _ => self.invalid.clone(),
        })
    }
}

/// What the row asks the host to do.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum NamedPresetEvent<K> {
    /// The user picked a preset: apply it.
    Apply(K),
    /// A name was committed for a new preset made of the current settings.
    #[non_exhaustive]
    Create {
        /// The name.
        name: String,
    },
    /// A name was committed for `key`.
    #[non_exhaustive]
    Rename {
        /// The preset.
        key: K,
        /// The new name.
        text: String,
    },
    /// Delete the preset.
    Delete(K),
    /// A file entry asks for its dialog.
    File(PresetFileRequest),
}

/// What a named preset row reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host carries out the row's events"]
pub struct NamedPresetOutput<K> {
    /// The row's group.
    pub response: Response,
    /// What the host carries out, in order.
    pub events: Vec<NamedPresetEvent<K>>,
    /// What the picker's browser reported besides the pick: renames, deletes and the footer's buttons.
    pub picker: Vec<PresetEvent<K>>,
}

impl<K> Outcome for NamedPresetOutput<K> {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The name being typed: the preset it renames, or none for a new preset.
#[derive(Clone)]
struct Draft<K> {
    target: Option<K>,
    text: String,
    /// The prompt has just opened and asks for the focus.
    focus: bool,
    /// The control that opened the prompt: where the focus goes when Escape closes the prompt in a dialog or a popup.
    opener: Option<Id>,
}

/// How the name prompt closed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptEnd {
    /// A name was committed, Cancel was pressed, or an Escape closed it that had already moved the focus elsewhere.
    Closed,
    /// Escape closed it with the focus in it.
    Escaped,
}

/// What a command of the row asked for in this pass.
enum Ask {
    New,
    /// By the key, on the picker, or else from a menu.
    Rename {
        by_key: bool,
    },
    Delete,
    File(PresetCommands),
}

/// A preset picker with the commands that make, rename and delete presets.
///
/// - **Picker.** The host builds the `PresetPicker` and its bindings; a pick comes back as `Apply`.
/// - **Prompt.** New opens the name field, focused, with the suggestion; Rename opens it with the current name. The host's
///   `check_name` refuses a name, and the message shows through the field. A name equal to the current name, ignoring
///   case, is no clash with itself, and the same name changes nothing. Escape in the prompt closes it and nothing around
///   it, and gives the focus back to the control that opened it.
/// - **Built-in presets.** `built_in` presets cannot be renamed or deleted, and show "(built-in)" after their name
///   unless the scope's [`BuiltInMark`] is `Untagged`.
/// - **Files.** `files` adds its Load, Replace and Save entries.
/// - **Style.** `Buttons` (the default) puts the file entries and New… as buttons after the picker, with Rename… and
///   Delete as the picker's context menu; `Menu` puts them all in one "Manage presets" menu; `Icons` puts Save and
///   Delete icon buttons, then the file entries, after the picker, with Rename… as the picker's context menu and the
///   prompt on its own line under the row: the field, its placeholder naming it, and Save (OK for a rename), with
///   Escape to close it.
/// - **Keys.** F2 on the picker renames a user preset ([`NamedPresetCommands`] has the keys).
#[must_use = "show the row with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
#[pattern(probe(NamedPresetRow<'static, u32>))]
pub struct NamedPresetRow<'a, K: Value + Eq + Hash + crate::contract::MemoProps + 'static> {
    label: Label,
    picker: PresetPicker<'a, K>,
    /// The name the New prompt starts with, and the name an empty field stands for.
    #[prop(into)]
    suggest_name: Option<String>,
    /// Whether a typed name may be used.
    #[prop]
    check_name: Option<NameCheck<'a>>,
    /// Which presets are built in.
    #[prop(func = "Fn(&K) -> bool")]
    built_in: Option<RowTest<'a, K>>,
    /// The file entries of the menu.
    #[prop]
    files: Option<&'a PresetFiles<'a, K>>,
    /// How the commands are laid out.
    #[prop]
    style: NamedPresetStyle,
    /// Where the label sits: beside the picker and its commands (the field's default), or above them, so the picker
    /// and its commands share the full width on one line.
    #[prop]
    layout: Option<FieldLayout>,
    /// Names the row's parts for automation under `key`: `<key>.save` (New… or Save as New Preset…), `<key>.delete`,
    /// the file entries `<key>.import` (Load…), `<key>.replace`, `<key>.export` (Save…) and `<key>.folder`, and the
    /// name prompt's `<key>.name` field and `<key>.ok` button.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
}

impl<'a, K: Value + Eq + Hash + crate::contract::MemoProps + 'static> NamedPresetRow<'a, K> {
    /// A row named `label` around `picker`.
    pub fn new(label: impl Into<Label>, picker: PresetPicker<'a, K>) -> Self {
        NamedPresetRow {
            label: label.into(),
            picker,
            suggest_name: None,
            check_name: None,
            built_in: None,
            files: None,
            style: NamedPresetStyle::default(),
            layout: None,
            automation_key: None,
        }
    }

    /// Shows the row and reports what the host carries out.
    pub fn show(self, ui: &mut Ui) -> NamedPresetOutput<K> {
        let NamedPresetRow { label, picker, suggest_name, check_name, built_in, files, style, layout, automation_key } = self;
        let key = |part: &str| automation_key.as_deref().map(|key| part_key(key, part));
        let env = Env::of(ui);
        let words = env.words::<PresetWords>();
        let common = env.words::<CommonWords>();
        let mark = env.get::<BuiltInMark>();
        let kept = picker.preset_source().rows(ui.ctx(), &env);
        let rows = kept.as_slice();
        let is_built_in = |key: &K| built_in.as_ref().is_some_and(|test| test.passes(key));
        let suggestion = suggest_name.as_deref().unwrap_or("");
        let mut picker = Some(picker);
        let mut held: Option<K> = None;
        let mut events: Vec<NamedPresetEvent<K>> = Vec::new();
        let mut from_picker: Vec<PresetEvent<K>> = Vec::new();

        let field = Field::new(label.clone()).command_scope(NamedPresetCommands::SCOPE);
        let field = match layout {
            Some(layout) => field.layout(layout),
            None => field,
        };
        let shown = field.show(ui, |ui, body| {
            if let Some(shown) = picker.as_mut() {
                held = shown.held_key(body);
            }
            let current = held.as_ref().and_then(|key| rows.iter().find(|row| !row.is_group() && row.key == *key));
            let user = current.filter(|row| !is_built_in(&row.key));
            if let Some(row) = current.filter(|row| is_built_in(&row.key))
                && mark == BuiltInMark::Tagged
                && let Some(shown) = picker.take()
            {
                picker = Some(shown.display_name(words.built_in.fill(&[("name", row.label.as_str())])));
            }
            let naming = body.memory::<Option<Draft<K>>>();
            // `Icons` draws the prompt on its own line under the row; the other styles keep it inside their row.
            let below = style == NamedPresetStyle::Icons;
            let prompt = Prompt { rows, check_name: check_name.as_ref(), suggestion, words: &words, common: &common, key: &key, own_line: below };
            // The control that has the focus back, once every control of the row has run: New… is enabled again only then.
            let mut give_back: Option<Id> = None;
            Row::new().wrap(true).show(ui, |ui, row| {
                let mut field: Option<Response> = None;
                // The row's body runs more than once in a pass: each run shows its own copy of the picker.
                if let Some(picker) = picker.as_mut() {
                    let out = picker.reborrowed().show(ui);
                    field = Some(out.edit.response.clone());
                    if let Some(key) = out.picked {
                        if naming.as_ref().and_then(|draft| draft.target.as_ref()).is_some_and(|target| *target != key) {
                            *naming = None;
                        }
                        events.push(NamedPresetEvent::Apply(key));
                    }
                    from_picker.extend(out.events);
                }

                if !below
                    && let Some(draft) = naming.as_mut()
                    && let Some(end) = prompt.show(ui, row, draft, &mut events)
                {
                    give_back = draft.opener.filter(|_| end == PromptEnd::Escaped);
                    *naming = None;
                }

                // Under `Icons` the prompt below runs after the buttons, so Save cannot follow its open state in the
                // same pass: Save stays enabled and asks for a new name again while a prompt is open.
                let idle = below || naming.is_none();
                for (command, enabled) in
                    [(NamedPresetCommands::New, idle), (NamedPresetCommands::Rename, user.is_some()), (NamedPresetCommands::Delete, user.is_some())]
                {
                    row.publish(command, CommandState::new().enabled(enabled));
                }
                let mut asked: Vec<Ask> = Vec::new();
                // The control New… is run from, and the menu's button under `Menu`.
                let runs_new = match style {
                    NamedPresetStyle::Buttons => {
                        file_buttons(ui, files, held.as_ref(), &key, false);
                        let new = keyed(Button::new(Label::Empty).command(NamedPresetCommands::New).keeps_name(true), key("save")).show(ui);
                        if let Some(field) = &field {
                            let _ = Menu::new(words.more.clone()).opened_by(field, Trigger::Context).show(ui, |ui, _| {
                                let _ = MenuItem::command(NamedPresetCommands::Rename).show(ui);
                                let _ = keyed(MenuItem::command(NamedPresetCommands::Delete), key("delete")).show(ui);
                            });
                        }
                        new.id
                    }
                    NamedPresetStyle::Icons => {
                        // Both buttons run their command, whose published state disables Delete for a built-in
                        // preset or no row and Save while the prompt is open.
                        let save = IconButton::command(IconId::new("save_to_preset"), NamedPresetCommands::New)
                            .label(words.save_as_new.clone())
                            .keeps_name(true);
                        let save = keyed(save, key("save")).show(ui);
                        let delete_last = Env::of(ui).get::<NamedPresetIconOrder>() == NamedPresetIconOrder::DeleteLast;
                        if delete_last {
                            file_buttons(ui, files, held.as_ref(), &key, true);
                        }
                        let delete = IconButton::command(IconId::new("trash"), NamedPresetCommands::Delete).keeps_name(true);
                        let _ = keyed(delete, key("delete")).show(ui);
                        if !delete_last {
                            file_buttons(ui, files, held.as_ref(), &key, true);
                        }
                        if let Some(field) = &field {
                            let _ = Menu::new(words.more.clone()).opened_by(field, Trigger::Context).show(ui, |ui, _| {
                                let _ = MenuItem::command(NamedPresetCommands::Rename).show(ui);
                            });
                        }
                        save.id
                    }
                    NamedPresetStyle::Menu => {
                        let more = IconButton::new(IconId::new("more")).label(words.more.clone()).show(ui);
                        let _ = Menu::new(words.more.clone()).opened_by(&more, Trigger::Click).show(ui, |ui, _| {
                            let _ = keyed(MenuItem::command(NamedPresetCommands::New).label(words.save_as_new.clone()), key("save")).show(ui);
                            let _ = MenuItem::command(NamedPresetCommands::Rename).show(ui);
                            let _ = keyed(MenuItem::command(NamedPresetCommands::Delete), key("delete")).show(ui);
                            let Some(files) = files else { return };
                            let commands = files.commands();
                            if !commands.is_empty() {
                                Divider::horizontal().show(ui);
                            }
                            for command in commands {
                                let item = MenuItem::command(command).enabled(files.enabled(command, held.as_ref()));
                                let _ = keyed(item, file_part(command).and_then(key)).show(ui);
                            }
                        });
                        more.id
                    }
                };
                while let Some((command, fired)) = row.take_command::<NamedPresetCommands>() {
                    asked.push(match command {
                        NamedPresetCommands::New => Ask::New,
                        NamedPresetCommands::Rename => Ask::Rename { by_key: fired.source == FireSource::Key },
                        NamedPresetCommands::Delete => Ask::Delete,
                    });
                }
                // The file entries are bound to their commands, which fire instead of a click: the row takes those its
                // own entries offer, whichever style showed them and whether a click or the automation ran them.
                if let Some(files) = files {
                    let offered = files.commands();
                    while let Some((command, _)) = row.take_command::<PresetCommands>() {
                        if offered.contains(&command) {
                            asked.push(Ask::File(command));
                        }
                    }
                }
                for ask in asked {
                    match ask {
                        Ask::New => *naming = Some(Draft { target: None, text: suggestion.to_owned(), focus: true, opener: Some(runs_new) }),
                        Ask::Rename { by_key } => {
                            if let Some(row) = user {
                                let picker = field.as_ref().map(|field| field.id);
                                let opener = if style == NamedPresetStyle::Menu && !by_key { Some(runs_new) } else { picker };
                                *naming = Some(Draft { target: Some(row.key.clone()), text: row.label.clone(), focus: true, opener });
                            }
                        }
                        Ask::Delete => {
                            if let Some(row) = user {
                                if naming.as_ref().and_then(|draft| draft.target.as_ref()) == Some(&row.key) {
                                    *naming = None;
                                }
                                events.push(NamedPresetEvent::Delete(row.key.clone()));
                            }
                        }
                        Ask::File(command) => {
                            if let Some(request) = files.and_then(|files| files.request(command, held.as_ref())) {
                                events.push(NamedPresetEvent::File(request));
                            }
                        }
                    }
                }
            });
            // The field's body stacks its children, so this row sits on its own line under the picker's row. The line
            // is one unwrapped row across the width: the name field takes the room Save leaves, never below its least,
            // where a wrapping row would give the field the whole line and set Save under it.
            if below && naming.is_some() {
                let _ = Row::new().fill_width().show(ui, |ui, line| {
                    if let Some(draft) = naming.as_mut()
                        && let Some(end) = prompt.show(ui, line, draft, &mut events)
                    {
                        give_back = draft.opener.filter(|_| end == PromptEnd::Escaped);
                        *naming = None;
                    }
                });
            }
            if let Some(opener) = give_back.filter(|_| focus::running_in_layer(ui.ctx())) {
                focus::request(ui.ctx(), FocusTarget::Id(opener));
            }
        });
        NamedPresetOutput { response: shown.output, events, picker: from_picker }
    }
}

/// `component` keyed with `key` when the row has one.
fn keyed<C: crate::contract::Props>(component: C, key: Option<Arc<str>>) -> C {
    match key {
        Some(key) => component.automation_key(key),
        None => component,
    }
}

/// The file entries as buttons after a row's own buttons, each bound to its command.
fn file_buttons<K>(ui: &mut Ui, files: Option<&PresetFiles<'_, K>>, held: Option<&K>, key: &dyn Fn(&str) -> Option<Arc<str>>, icons: bool) {
    let Some(files) = files else { return };
    for command in files.commands() {
        let enabled = files.enabled(command, held);
        let part = file_part(command).and_then(key);
        // Under `Icons` each entry is an icon button named by its command, as Save and Delete beside it are.
        match file_icon(command).filter(|_| icons) {
            Some(icon) => {
                let _ = keyed(IconButton::command(IconId::new(icon), command).keeps_name(true).enabled(enabled), part).show(ui);
            }
            None => {
                let _ = keyed(Button::new(Label::Empty).command(command).keeps_name(true).enabled(enabled), part).show(ui);
            }
        }
    }
}

/// The glyph of a file entry's icon button (`NamedPresetStyle::Icons`): Load… opens a file, Replace… refreshes the
/// list from a file, Save… exports and Show Folder shows the folder. Load… is not the import tray, which reads as the
/// row's Save as New beside it.
fn file_icon(command: PresetCommands) -> Option<&'static str> {
    match command {
        PresetCommands::Load => Some("folder_open"),
        PresetCommands::Replace => Some("refresh"),
        PresetCommands::Save => Some("export"),
        PresetCommands::RevealFolder => Some("folder"),
        _ => None,
    }
}

/// The part a file entry is keyed as under the row's key: `import` (Load…), `replace`, `export` (Save…) and `folder`
/// (Show Folder). Save… is `export` because `save` is the row's New….
fn file_part(command: PresetCommands) -> Option<&'static str> {
    match command {
        PresetCommands::Load => Some("import"),
        PresetCommands::Replace => Some("replace"),
        PresetCommands::Save => Some("export"),
        PresetCommands::RevealFolder => Some("folder"),
        _ => None,
    }
}

/// What the name prompt reads: the rows, the host's check, the suggestion and the words.
struct Prompt<'p, 'c, K> {
    rows: &'p [PresetRow<K>],
    check_name: Option<&'p NameCheck<'c>>,
    suggestion: &'p str,
    words: &'p PresetWords,
    common: &'p CommonWords,
    /// The row's key for a part, when the row has a key.
    key: &'p dyn Fn(&str) -> Option<Arc<str>>,
    /// The prompt has its own line under the row (`NamedPresetStyle::Icons`): the field names itself by its
    /// placeholder, with no label beside it, the commit button of a new preset says Save, and Escape is its cancel.
    own_line: bool,
}

impl<K: Value + Eq + Hash + crate::contract::MemoProps + 'static> Prompt<'_, '_, K> {
    /// Shows the name field of `draft` with OK and Cancel in the row of `cx`, pushes a committed name to `events`, and
    /// tells how the prompt closed, if it did.
    fn show(&self, ui: &mut Ui, cx: &mut BodyCx<'_>, draft: &mut Draft<K>, events: &mut Vec<NamedPresetEvent<K>>) -> Option<PromptEnd> {
        let words = self.words;
        let fallback = draft.target.is_none().then_some(self.suggestion);
        let target_label = draft.target.as_ref().and_then(|key| self.rows.iter().find(|row| row.key == *key)).map(|row| row.label.as_str());
        let naming = Naming { check_name: self.check_name, fallback, own: target_label, taken: &words.name_taken, invalid: &words.name_invalid };
        let field = Field::new(words.name.clone()).id_salt("name");
        let field = if self.own_line { field.layout(FieldLayout::Inside) } else { field };
        let edit = field
            .show(ui, |ui, _| {
                let bind = Bind::given(draft.text.clone()).check_with(&naming, |naming, text| {
                    match naming.problem(&effective_name(text, naming.fallback)) {
                        Some(message) => Validity::Refuse(Message::new(message)),
                        None => Validity::Ok,
                    }
                });
                let text = TextField::new(words.name.clone(), bind).id_salt("name-text").select_on_focus().submits();
                let text = if self.own_line { text.placeholder(words.preset_name.clone()) } else { text };
                keyed(text, (self.key)("name")).show(ui)
            })
            .inner;
        let (mut submitted, mut escaped) = (false, false);
        let field = edit.as_ref().map(|edit| edit.response.id);
        if let Some(edit) = edit {
            if draft.focus {
                draft.focus = !focus::request(ui.ctx(), FocusTarget::Id(edit.response.id));
            }
            if let Some(value) = edit.value() {
                draft.text.clone_from(value);
            }
            (submitted, escaped) = (edit.submitted, edit.escaped);
        }
        let commit = if self.own_line && draft.target.is_none() { words.save.clone() } else { self.common.ok.clone() };
        // On its own line the prompt is a row of the panel, not a dialog: its commit stands plain beside the field, as
        // the panel's other buttons; the prompt with Cancel ends in the primary commit, as a dialog's footer does.
        let commit = Button::new(commit).id_salt("ok");
        let commit = if self.own_line { commit } else { commit.variant(Variant::PRIMARY) };
        let ok = keyed(commit, (self.key)("ok")).show(ui);
        // On its own line the prompt is the field and its commit button, so both fit beside each other: Escape closes it.
        let cancel = (!self.own_line).then(|| Button::new(self.common.cancel.clone()).id_salt("cancel").show(ui));
        // The field leaves an Escape it has no use for, and in a modal dialog every one, to the scope around it: the
        // prompt takes it first. A popup opened from the prompt holds the focus, and so keeps its own Escape.
        let stops = [field, Some(ok.id), cancel.as_ref().map(|cancel| cancel.id)];
        let focused = stops.into_iter().flatten().any(|id| focus::is_focused(ui.ctx(), id));
        // Whether one of the keys came before the Escape the prompt has in this pass; `None` when it has none.
        let before_escape = |commits: &[Key]| keys::pressed_before_escape(ui.ctx(), commits).filter(|_| focused || escaped);
        let entered = before_escape(&[Key::Enter]);
        // A field that gives up the focus on Escape reports no Enter of that pass. It has not read what was typed in the
        // pass either, so the name is known only when nothing was typed before the Enter.
        let left_after_enter = escaped && entered == Some(true) && keys::typing_starts_with(ui.ctx(), Key::Enter);
        let submits =
            (submitted && entered != Some(false)) || left_after_enter || (clicked(&ok) && before_escape(&[Key::Enter, Key::Space]) != Some(false));
        let cancelled = cancel.is_some_and(|cancel| clicked(&cancel));
        let name = effective_name(&draft.text, fallback);
        if submits && !cancelled && !name.is_empty() && naming.problem(&name).is_none() {
            match draft.target.clone() {
                None => events.push(NamedPresetEvent::Create { name }),
                Some(key) if target_label != Some(name.as_str()) => events.push(NamedPresetEvent::Rename { key, text: name }),
                Some(_) => {}
            }
            return Some(PromptEnd::Closed);
        }
        // A field that took the Escape and reports the pass's Enter doesn't report the Escape, which closes the prompt all the
        // same: the Enter came after it or committed nothing.
        if (focused && cx.take_cancel()) || escaped || (submitted && entered.is_some()) {
            // A field that keeps its Escape has let go of the focus by now, and nothing else has taken it.
            let lost = focused || !focus::has_any(ui.ctx());
            return Some(if lost { PromptEnd::Escaped } else { PromptEnd::Closed });
        }
        cancelled.then_some(PromptEnd::Closed)
    }
}

/// The name a field stands for: what was typed, else the suggestion.
fn effective_name(text: &str, suggestion: Option<&str>) -> String {
    let typed = text.trim();
    if typed.is_empty() { suggestion.unwrap_or("").trim().to_owned() } else { typed.to_owned() }
}
