//! `NamedPresetRow`: a preset picker with a name prompt and the commands New, Rename, Delete and the file entries, as
//! buttons, icon buttons or one menu.
//!
//! The host keeps the library and performs every event the row reports. New and Rename open the prompt: Enter or OK
//! commits the name, Escape or Cancel closes it, and a name the host refuses shows its message under the field and
//! keeps the prompt open.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::event::PresetEvent;
use super::files::{PresetFileRequest, PresetFiles};
use super::model::{PresetError, PresetRow, same_name};
use super::panel_menu::PresetCommands;
use super::picker::PresetPicker;
use super::words::PresetWords;
use crate::buttons::{Button, IconButton};
use crate::contract::{
    Bind, FieldLayout, MemoKey, MemoProps, Outcome, Props as _, Remember as _, Show as _, ShowContainer as _, Trigger, Validity, clicked,
};
use crate::display::Divider;
use crate::form::Field;
use crate::layout::fits_one_line_narrowed;
use crate::layout_components::Row;
use crate::list::RowTest;
use crate::menu::{Menu, MenuItem};
use crate::runtime::access::part_key;
use crate::runtime::commands::{CommandSet as _, CommandState, Commands as _};
use crate::runtime::env::{Env, Label, Message};
use crate::runtime::focus::{self, FocusTarget};
use crate::runtime::words::CommonWords;
use crate::text::TextField;
use craft_behavior::{IconId, Value};
use craft_theme::Variant;
use egui::{Response, Ui};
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
    others: Vec<&'n str>,
    taken: &'n Label,
    invalid: &'n Label,
}

impl<'n, 'c> Naming<'n, 'c> {
    /// A new name checked by `check_name`, refused with `taken` or `invalid`.
    pub fn new(check_name: Option<&'n NameCheck<'c>>, taken: &'n Label, invalid: &'n Label) -> Self {
        Naming { check_name, fallback: None, own: None, others: Vec::new(), taken, invalid }
    }

    /// The same check for a new name of the preset `key` of `rows`. Its present name is not refused, and another case of
    /// that name is no clash unless another preset of `rows` has it.
    pub fn renaming<K: PartialEq>(mut self, rows: &'n [PresetRow<K>], key: &K) -> Self {
        (self.own, self.others) = own_and_others(rows, key);
        self
    }

    /// Why `name` cannot be used, as the field shows it; an empty name is not refused here.
    pub fn problem(&self, name: &str) -> Option<Label> {
        name_refusal(self.own, &self.others, name, |name| self.check_name?.refuses(name), self.taken, self.invalid)
    }
}

/// The name of the preset `key` of `rows`, and the names of the other presets.
pub(super) fn own_and_others<'r, K: PartialEq>(rows: &'r [PresetRow<K>], key: &K) -> (Option<&'r str>, Vec<&'r str>) {
    let presets = || rows.iter().filter(|row| !row.is_group());
    let own = presets().find(|row| row.key == *key).map(|row| row.label.as_str());
    (own, presets().filter(|row| row.key != *key).map(|row| row.label.as_str()).collect())
}

/// Why `check` refuses `name` for the preset named `own`: `taken` or `invalid`. An empty name and `own` itself are not
/// refused. Another case of `own` is not `taken` unless one of `others` has it.
pub(super) fn name_refusal(
    own: Option<&str>,
    others: &[&str],
    name: &str,
    check: impl FnOnce(&str) -> Option<PresetError>,
    taken: &Label,
    invalid: &Label,
) -> Option<Label> {
    if name.is_empty() || own == Some(name) {
        return None;
    }
    match check(name)? {
        PresetError::NameTaken => {
            let clash = !own.is_some_and(|own| same_name(own, name)) || others.iter().any(|other| same_name(other.trim(), name));
            clash.then(|| taken.clone())
        }
        _ => Some(invalid.clone()),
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
    /// [`into_events`](Self::into_events) gives the renames and deletes together with `events`.
    pub picker: Vec<PresetEvent<K>>,
}

impl<K> NamedPresetOutput<K> {
    /// The row's `events`, then each rename and delete from the picker's open list as the row's own event. Those of a
    /// preset that passes `built_in` are left out.
    pub fn into_events(self, built_in: impl Fn(&K) -> bool) -> Vec<NamedPresetEvent<K>> {
        let mut events = self.events;
        events.extend(self.picker.into_iter().filter_map(|event| match event {
            PresetEvent::Rename { key, text } if !built_in(&key) => Some(NamedPresetEvent::Rename { key, text }),
            PresetEvent::Delete(key) if !built_in(&key) => Some(NamedPresetEvent::Delete(key)),
            _ => None,
        }));
        events
    }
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
}

/// What a command of the row asked for in this pass.
enum Ask {
    New,
    Rename,
    Delete,
    File(PresetCommands),
}

/// A preset picker with the commands that make, rename and delete presets.
///
/// - **Picker.** The host builds the `PresetPicker` and its bindings; a pick comes back as `Apply`.
/// - **Prompt.** New opens the name field, focused, with the suggestion; Rename opens it with the current name. The host's
///   `check_name` refuses a name, and the message shows through the field. Another case of the
///   current name is no clash unless another preset has it, and the same name changes nothing.
/// - **Built-in presets.** `built_in` presets cannot be renamed or deleted, and show "(built-in)" after their name
///   unless the scope's [`BuiltInMark`] is `Untagged`.
/// - **Files.** `files` adds its Load, Replace and Save entries.
/// - **Style.** `Buttons` (the default) puts the file entries and New… as buttons after the picker, with Rename… and
///   Delete as the picker's context menu; `Menu` puts them all in one "Manage presets" menu; `Icons` puts Save and
///   Delete icon buttons, then the file entries, after the picker, with Rename… as the picker's context menu and the
///   prompt on its own line under the row: the field, its placeholder naming it, and Save (OK for a rename), with
///   Escape to close it.
/// - **Narrow rooms.** The `Menu` button, and the Save and Delete icon buttons of `Icons`, stay on the picker's line: the
///   picker narrows for them and its name elides, and they wrap only where the picker at its least leaves them no room.
///   Text buttons and file entries, and a Delete after them, wrap.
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
            // A rename whose preset left the list has nothing to rename: the host deleted it, whoever asked for that.
            if naming.as_ref().and_then(|draft| draft.target.as_ref()).is_some_and(|target| !rows.iter().any(|row| row.key == *target)) {
                *naming = None;
            }
            // `Icons` draws the prompt on its own line under the row; the other styles keep it inside their row.
            let below = style == NamedPresetStyle::Icons;
            let prompt = Prompt { rows, check_name: check_name.as_ref(), suggestion, words: &words, common: &common, key: &key, own_line: below };
            // The `Icons` row's Delete follows its file entries under `DeleteLast`.
            let delete_last = files.is_some() && Env::of(ui).get::<NamedPresetIconOrder>() == NamedPresetIconOrder::DeleteLast;
            let delete_icon = |ui: &mut Ui| {
                let delete = IconButton::command(IconId::new("trash"), NamedPresetCommands::Delete).keeps_name(true);
                let _ = keyed(delete, key("delete")).show(ui);
            };
            Row::new().wrap(true).show(ui, |ui, row| {
                // Under `Icons` the prompt below runs after the buttons, so Save cannot follow its open state in the
                // same pass: Save stays enabled and asks for a new name again while a prompt is open.
                let idle = below || naming.is_none();
                for (command, enabled) in
                    [(NamedPresetCommands::New, idle), (NamedPresetCommands::Rename, user.is_some()), (NamedPresetCommands::Delete, user.is_some())]
                {
                    row.publish(command, CommandState::new().enabled(enabled));
                }
                let mut field: Option<Response> = None;
                let mut line = |ui: &mut Ui| {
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
                    match style {
                        NamedPresetStyle::Buttons => {}
                        NamedPresetStyle::Icons => {
                            // Both buttons run their command, whose published state disables Delete for a built-in
                            // preset or no row.
                            let save = IconButton::command(IconId::new("save_to_preset"), NamedPresetCommands::New)
                                .label(words.save_as_new.clone())
                                .keeps_name(true);
                            let _ = keyed(save, key("save")).show(ui);
                            if !delete_last {
                                delete_icon(ui);
                            }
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
                        }
                    }
                };
                if style == NamedPresetStyle::Buttons {
                    line(ui);
                } else {
                    // The picker and the style's own icon buttons stay on one line: in a narrow panel the picker
                    // narrows, and its name elides, before a button leaves its line. They wrap only where the picker
                    // at its least leaves the buttons no room.
                    let fits = fits_one_line_narrowed(ui, row.id.with("line"), |ui| {
                        Row::new().show(ui, |ui, _| line(ui));
                    });
                    Row::new().wrap(!fits).show(ui, |ui, _| line(ui));
                }

                if !below
                    && let Some(draft) = naming.as_mut()
                    && prompt.show(ui, draft, &mut events)
                {
                    *naming = None;
                }
                // A pick or the prompt closed the name field in this pass: New… is enabled again at once.
                if !idle && naming.is_none() {
                    row.publish(NamedPresetCommands::New, CommandState::new().enabled(true));
                }
                let mut asked: Vec<Ask> = Vec::new();
                match style {
                    NamedPresetStyle::Buttons => {
                        file_buttons(ui, files, held.as_ref(), &key, false);
                        let _ = keyed(Button::new(Label::Empty).command(NamedPresetCommands::New).keeps_name(true), key("save")).show(ui);
                        if let Some(field) = &field {
                            let _ = Menu::new(words.more.clone()).opened_by(field, Trigger::Context).show(ui, |ui, _| {
                                let _ = MenuItem::command(NamedPresetCommands::Rename).show(ui);
                                let _ = keyed(MenuItem::command(NamedPresetCommands::Delete), key("delete")).show(ui);
                            });
                        }
                    }
                    NamedPresetStyle::Icons => {
                        file_buttons(ui, files, held.as_ref(), &key, true);
                        if delete_last {
                            delete_icon(ui);
                        }
                        if let Some(field) = &field {
                            let _ = Menu::new(words.more.clone()).opened_by(field, Trigger::Context).show(ui, |ui, _| {
                                let _ = MenuItem::command(NamedPresetCommands::Rename).show(ui);
                            });
                        }
                    }
                    NamedPresetStyle::Menu => {}
                }
                while let Some((command, _)) = row.take_command::<NamedPresetCommands>() {
                    asked.push(match command {
                        NamedPresetCommands::New => Ask::New,
                        NamedPresetCommands::Rename => Ask::Rename,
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
                        Ask::New => *naming = Some(Draft { target: None, text: suggestion.to_owned(), focus: true }),
                        Ask::Rename => {
                            if let Some(row) = user {
                                *naming = Some(Draft { target: Some(row.key.clone()), text: row.label.clone(), focus: true });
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
                let _ = Row::new().fill_width().show(ui, |ui, _| {
                    if let Some(draft) = naming.as_mut()
                        && prompt.show(ui, draft, &mut events)
                    {
                        *naming = None;
                    }
                });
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
    /// Shows the name field of `draft` with OK and Cancel, pushes a committed name to `events`, and tells whether the
    /// prompt closed.
    fn show(&self, ui: &mut Ui, draft: &mut Draft<K>, events: &mut Vec<NamedPresetEvent<K>>) -> bool {
        let words = self.words;
        let fallback = draft.target.is_none().then_some(self.suggestion);
        let target_label = draft.target.as_ref().and_then(|key| self.rows.iter().find(|row| row.key == *key)).map(|row| row.label.as_str());
        let naming = Naming { fallback, ..Naming::new(self.check_name, &words.name_taken, &words.name_invalid) };
        let naming = match &draft.target {
            Some(key) => naming.renaming(self.rows, key),
            None => naming,
        };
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
        let ok = clicked(&keyed(commit, (self.key)("ok")).show(ui));
        // On its own line the prompt is the field and its commit button, so both fit beside each other: Escape closes it.
        let cancel = !self.own_line && clicked(&Button::new(self.common.cancel.clone()).id_salt("cancel").show(ui));
        let name = effective_name(&draft.text, fallback);
        if cancel || escaped {
            return true;
        }
        if (ok || submitted) && !name.is_empty() && naming.problem(&name).is_none() {
            match draft.target.clone() {
                None => events.push(NamedPresetEvent::Create { name }),
                Some(key) if target_label != Some(name.as_str()) => events.push(NamedPresetEvent::Rename { key, text: name }),
                Some(_) => {}
            }
            return true;
        }
        false
    }
}

/// The name a field stands for: what was typed, else the suggestion.
fn effective_name(text: &str, suggestion: Option<&str>) -> String {
    let typed = text.trim();
    if typed.is_empty() { suggestion.unwrap_or("").trim().to_owned() } else { typed.to_owned() }
}
