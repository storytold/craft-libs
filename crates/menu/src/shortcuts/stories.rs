//! Stories of the Keyboard Shortcuts dialog: one per state the dialog is required to show, over one keymap.

use craft_keymap::{
    Binding, Button, Chord, Click, CommandDef, CommandKind, ContextRule, Flavor, ForeignEntry, ForeignKey, ForeignSet, ImportOptions, Key, Keymap,
    Overrides, Platform, Profiles, Scope, Scopes, Trigger,
};
use craft_ui::contract::Show as _;
use craft_ui::display::Text;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use super::rows::{RowSort, SortBy};
use super::state::{DialogState, Env, Target};
use super::words::Say;
use super::{ClickCells, DialogTab, HoldSetting, KeyboardPlace, Layout, Options, ShortcutsDialog, ShortcutsPage};

#[allow(clippy::panic, reason = "the story's own fixed chords are valid")]
fn binding(text: &str) -> Binding {
    Binding::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// A small app: file commands, two tools that both default to `M` (the conflict), and commands of the Timeline
/// panel.
pub(super) fn keymap() -> Keymap {
    keymap_with(Vec::new())
}

/// The stories' keymap with `extra` commands after its own.
fn keymap_with(extra: Vec<CommandDef>) -> Keymap {
    let timeline = Scope::new("Timeline").unwrap_or_else(Scope::app);
    let mut catalog = vec![
        CommandDef::new("file.save", "Save", Scope::app()).with_path(path(&["File", "Save"])).with_default(binding("Cmd+S")),
        CommandDef::new("file.export", "Export", Scope::app()).with_path(path(&["File", "Export"])).with_default(binding("Cmd+E")),
        CommandDef::new("tool.marquee", "Marquee Tool", Scope::app()).with_default(binding("M")),
        CommandDef::new("tool.move", "Move Tool", Scope::app()).with_default(binding("M")),
        CommandDef::new("timeline.loop", "Loop", timeline.clone()).with_default(binding("L")),
        CommandDef::new("timeline.play", "Play", timeline).with_default(binding("Space")),
    ];
    catalog.extend(extra);
    Keymap::new(catalog, Scopes::new().with_panel("Timeline"), Platform::Linux)
}

fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_owned()).collect()
}

/// A second Export under File > Export, in the Timeline panel: an entry naming File > Export fits both.
fn twin_export() -> Vec<CommandDef> {
    let timeline = Scope::new("Timeline").unwrap_or_else(Scope::app);
    vec![CommandDef::new("timeline.export", "Export", timeline).with_path(path(&["File", "Export"])).with_default(binding("Cmd+Shift+E"))]
}

/// A pointer gesture bound to Shift with the primary button, whose clicks are its only shortcuts.
fn gesture() -> Vec<CommandDef> {
    vec![CommandDef::new("mouse.line", "Paint a straight line", Scope::app()).with_kind(CommandKind::Gesture).with_default(binding("Shift+LMB"))]
}

/// What a story sets up besides its options.
#[derive(Clone, Copy, Default)]
struct Setup {
    /// The dialog shows named sets.
    sets: bool,
    /// The dialog has an app tab.
    tabs: bool,
    /// The dialog shows the Hold Shortcuts setting, on or off.
    holds: Option<bool>,
    /// The keymap has a second Export ([`twin_export`]).
    twin_export: bool,
    /// The keymap has a pointer gesture ([`gesture`]).
    gesture: bool,
}

/// The delay the stories' hold setting starts at, in seconds.
const HOLD_DELAY: f64 = 0.4;
/// The delays the stories' hold setting accepts, in seconds.
const HOLD_DELAYS: std::ops::RangeInclusive<f64> = 0.1..=2.0;

/// The dialog in the state `prepare` leaves it in. The state is built each pass: the stories do not drive it.
fn scene(ui: &mut Ui, options: &Options, setup: Setup, prepare: impl FnOnce(&mut Env<'_>, &mut DialogState)) -> StoryOutput {
    let mut extra = if setup.twin_export { twin_export() } else { Vec::new() };
    if setup.gesture {
        extra.extend(gesture());
    }
    let mut keymap = keymap_with(extra);
    let mut profiles = Profiles::default();
    let builtins = vec![("Defaults", Overrides::new())];
    if setup.sets {
        let _ = profiles.save_as("Mine", Overrides::new(), &builtins);
    }
    let mut holds = setup.holds.map(|on| HoldSetting { on, delay: HOLD_DELAY, range: HOLD_DELAYS });
    let mut state = DialogState::new();
    let say = Say::of(ui);
    {
        let sets = setup.sets.then(|| (&mut profiles, &builtins[..]));
        let mut env = Env { keymap: &mut keymap, sets, options, tabs: None, text: &say, holds: holds.as_mut(), key: None, under_sets: None };
        state.begin(&mut env);
        prepare(&mut env, &mut state);
    }
    let mut tabs = [DialogTab::new("menus", "Menus", |ui| {
        Text::new("Menu colours").show(ui);
        false
    })];
    let mut dialog = ShortcutsDialog::new(&mut keymap).options(options);
    if setup.sets {
        dialog = dialog.sets(&mut profiles, &builtins);
    }
    if setup.tabs {
        dialog = dialog.tabs(&mut tabs);
    }
    if let Some(holds) = holds.as_mut() {
        dialog = dialog.holds(holds);
    }
    dialog.show(ui, &mut state).into()
}

fn chord(text: &str) -> Chord {
    Chord::parse(text).unwrap_or(Chord::from(Key::F35))
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn shortcuts_dialog(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup::default(), |_, _| {})
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn recording(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup::default(), |env, state| {
        state.record(env, Target::Cell { command: "file.save".into(), old: Some(binding("Cmd+S")) });
    })
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn conflict_bar(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup::default(), |env, state| {
        state.record(env, Target::Cell { command: "file.export".into(), old: None });
        state.feed(env, &[chord("Cmd+S")], 0.0);
    })
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn message(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup::default(), |_, state| state.show_error("The file could not be read."))
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn detail_pane(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup::default(), |_, state| state.select(&"file.save".into()))
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn import_review(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup { sets: true, ..Setup::default() }, |env, state| {
        let read = |text: &str| ForeignKey::read(Some("Default"), text, Flavor::Windows);
        let set = ForeignSet::new(vec![
            ForeignEntry::new(Some("File"), ["Save"]).with_key(read("Ctrl+Alt+S")).at_line(3),
            ForeignEntry::new(Some("File"), ["Frobnicate"]).with_key(read("Ctrl+F")).at_line(4),
        ])
        .with_name("Theirs");
        let options = ImportOptions { contexts: vec![("Default".into(), ContextRule::Home)], ..ImportOptions::default() };
        state.review_import(env, set, options);
    })
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn keyboard_pane(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default().with(|o| o.keyboard = true), Setup::default(), |_, _| {})
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn keyboard_pane_above(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(
        ui,
        &Options::default().with(|o| {
            o.keyboard = true;
            o.keyboard_place = KeyboardPlace::Above;
        }),
        Setup::default(),
        |_, _| {},
    )
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn read_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default().with(|o| o.editable = false), Setup::default(), |_, _| {})
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn named_sets(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup { sets: true, ..Setup::default() }, |_, _| {})
}

/// The table sorted by its Shortcut header: one list with the Menu column, the command without a shortcut last.
#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn sorted_by_shortcut(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default().with(|o| o.sortable_columns = true), Setup::default(), |env, state| {
        env.keymap.clear(&"file.export".into());
        state.set_sort(Some(RowSort { by: SortBy::Shortcut, descending: false }));
    })
}

fn command_lists_options() -> Options {
    Options::default().with(|o| {
        o.layout = Layout::CommandLists;
        o.sort_by_label = true;
    })
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn command_lists(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &command_lists_options(), Setup::default(), |_, state| state.select(&"file.save".into()))
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn command_lists_conflict(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &command_lists_options(), Setup::default(), |env, state| {
        state.select(&"file.export".into());
        state.set_field(env, "file.export".into(), binding("Cmd+S").trigger);
    })
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn app_tabs(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup { tabs: true, ..Setup::default() }, |_, _| {})
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn holds_off(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup { holds: Some(false), ..Setup::default() }, |_, _| {})
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn holds_on(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup { holds: Some(true), ..Setup::default() }, |env, state| {
        state.commit(env, &"file.save".into(), None, Binding::new(Trigger::hold(chord("K"))));
    })
}

#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn hold_recording(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup { holds: Some(true), ..Setup::default() }, |env, state| {
        state.record(env, Target::HoldCell { command: "file.save".into(), old: None });
    })
}

/// The shortcuts page with Save's shortcut cell recording. The state is built each pass: the story does not drive it.
#[story(ShortcutsPage<'static>, covers = [], drive = Drive::Never)]
fn shortcuts_page(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut keymap = keymap();
    let options = Options::default();
    let mut state = DialogState::new();
    let say = Say::of(ui);
    {
        let mut env = Env { keymap: &mut keymap, sets: None, options: &options, tabs: None, text: &say, holds: None, key: None, under_sets: None };
        state.begin(&mut env);
        state.record(&mut env, Target::Cell { command: "file.save".into(), old: Some(binding("Cmd+S")) });
    }
    ShortcutsPage::new(&mut keymap).options(&options).show(ui, &mut state).into()
}

/// The options of the Mouse column stories.
fn click_options() -> Options {
    Options { clicks: ClickCells::Column, ..Options::default() }
}

/// The Mouse column ([`ClickCells::Column`]): Save has a click alternate beside its key, and a gesture's click is its
/// only shortcut.
#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn click_cells(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &click_options(), Setup { gesture: true, ..Setup::default() }, |env, state| {
        let click = Click::new(craft_keymap::Mods::ALT, Button::Middle).with_key(Key::K);
        state.commit(env, &"file.save".into(), None, Binding::new(Trigger::click(click)));
    })
}

/// A Mouse cell waiting for a button.
#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn click_recording(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &click_options(), Setup { gesture: true, ..Setup::default() }, |env, state| {
        state.record(env, Target::ClickCell { command: "file.save".into(), old: None });
    })
}

/// The width the explanation under the switch wraps at.
const NARROW: f32 = 360.0;

/// The Hold Shortcuts row in a narrow room: the explanation wraps under the switch.
#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn hold_explanation(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(NARROW.min(ui.available_width()));
    scene(ui, &Options::default(), Setup { holds: Some(true), ..Setup::default() }, |_, _| {})
}

/// A key whose key code the reader left undecided, with no matched default to vote on what it stands for.
#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn import_review_keys(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup { sets: true, ..Setup::default() }, |env, state| {
        let key = ForeignKey::code(Some("Default"), "Key 67", Some(67), None);
        let set = ForeignSet::new(vec![ForeignEntry::new(Some("File"), ["Save"]).with_key(key).at_line(3)]).with_name("Theirs");
        let options = ImportOptions { contexts: vec![("Default".into(), ContextRule::Home)], ..ImportOptions::default() };
        state.review_import(env, set, options);
    })
}

/// A matched entry, an unmatched one and one that fits both Exports, with suggestions to pick from.
#[story(ShortcutsDialog<'static>, covers = [], drive = Drive::Never)]
fn import_review_choices(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    scene(ui, &Options::default(), Setup { sets: true, twin_export: true, ..Setup::default() }, |env, state| {
        let read = |text: &str| ForeignKey::read(Some("Default"), text, Flavor::Windows);
        let set = ForeignSet::new(vec![
            ForeignEntry::new(Some("File"), ["Save"]).with_key(read("Ctrl+Alt+S")).at_line(3),
            ForeignEntry::new(Some("File"), ["Frobnicate"]).with_key(read("Ctrl+F")).at_line(4),
            ForeignEntry::new(Some("File"), ["Export"]).with_key(read("Ctrl+Shift+X")).at_line(5),
        ])
        .with_name("Theirs");
        let options = ImportOptions { contexts: vec![("Default".into(), ContextRule::Home)], suggest: true, ..ImportOptions::default() };
        state.review_import(env, set, options);
    })
}
