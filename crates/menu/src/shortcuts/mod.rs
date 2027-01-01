//! The Keyboard Shortcuts dialog: a table of the catalog with recording, conflicts, undo, named
//! sets, import review and a summary, over a [`Keymap`] and optionally [`Profiles`]. It edits the
//! keymap in place, so menus show new keys at once, and Cancel puts everything back as it was when
//! the dialog opened, or as the last Save left it.
//!
//! Adopt it in three steps:
//!
//! 1. Build the `Keymap` from the catalog and keep the built-in sets (`Builtins`), as
//!    `craft_keymap` describes.
//! 2. While the dialog is open, keep a [`DialogState`] and call [`ShortcutsDialog::show`] every
//!    pass. An app that hosts the dialog in its own preferences shows it from a [`DialogTab`] of
//!    its own pattern.
//! 3. Act on the [`ShortcutsOutput::outcome`] it returns, and drop the state when
//!    [`DialogState::is_open`] turns false.
//!
//! Apps that import other applications' sets read each file into a
//! [`ForeignSet`] and call [`ShortcutsDialog::review_import`].
//!
//! ```rust,ignore
//! use craft_menu::shortcuts::{DialogState, Options, Outcome, ShortcutsDialog};
//!
//! // "Keyboard Shortcuts…" opens it; "Edit Shortcut…" also calls `state.select(&command)`.
//! self.shortcuts = Some(DialogState::new());
//!
//! // Every pass while it is open:
//! if let Some(state) = &mut self.shortcuts {
//!     let dialog = ShortcutsDialog::new(&mut self.keymap).options(&self.shortcut_options);
//!     let dialog = dialog.sets(&mut self.settings.shortcut_sets, &BUILTINS);
//!     match dialog.show(ui, state).outcome {
//!         Some(Outcome::Ok) => self.save_settings(),
//!         // After each edit, and after a Cancel that undid edits.
//!         Some(Outcome::Changed) => self.rebuild_menus(),
//!         Some(Outcome::Import { formats, .. }) => self.pick_import_file(formats),
//!         Some(Outcome::Export { name, json, .. }) => self.save_file(&name, json),
//!         Some(Outcome::Summary { name, html, .. }) => self.show_summary(&name, html),
//!         Some(Outcome::Remembered { targets, codes }) => self.settings.import_answers.extend(targets, codes),
//!         _ => {}
//!     }
//!     if !state.is_open() {
//!         self.shortcuts = None;
//!     }
//! }
//! ```
//!
//! Outcomes:
//!
//! | Outcome | The app |
//! |---|---|
//! | `Ok` | Saves `Profiles` (with sets) or `keymap.overrides()`. Cancel reports it too after the user saved a set with Save: the keymap and the sets are then as that Save left them. |
//! | `Ok` in [`Layout::CommandLists`] | Close: there is no Cancel, each edit is applied at once and reported as `Changed`, so closing keeps them. |
//! | `Cancel` | Nothing to save: the keymap and the sets are as they were at open. When Cancel undid edits, `Changed` follows. |
//! | `Changed` | Updates its menus, or saves at once if it saves live. It comes after each edit and after a Cancel that undid edits. When a pass also has another outcome, `Changed` comes on the next pass; `is_open()` stays true until it has. |
//! | `Import { formats }` | Opens a file of one of the formats, then calls [`ShortcutsDialog::import_json`] (craft-keymap JSON, [`JSON_FORMAT`]) or reads it into a `ForeignSet` and calls [`ShortcutsDialog::review_import`]. |
//! | `Export { name, json }`, `ExportAs { format, name, keymap }` | Writes the set where the user chooses (a download on the web). |
//! | `Summary { name, html, text }` | Shows, saves or prints the summary. |
//! | `Remembered { targets, codes }` | Keeps the user's import answers for the next import (`ImportOptions::remembered` and `ImportOptions::codes`). |
//!
//! The crate never opens a file dialog or touches the file system. When the app's own step fails
//! while the dialog is open (a file it cannot read), [`DialogState::show_error`] shows the
//! translated message under the table until the user dismisses it or the next action replaces it.
//!
//! Key dispatch while the dialog is open: the runtime's key stage gives a recording component
//! every key, so the chord the user presses reaches the recorder and runs nothing. A native macOS
//! menu handles its key equivalents before the pass sees them, so Cmd+Q, Cmd+, and the other menu
//! chords never reach the recorder; while [`DialogState::is_recording`] is true, pause them.
//!
//! The dialog reads its words from [`ShortcutWords`], which the app translates like any word set;
//! key names come from the display words, and the direction from the environment: a right-to-left
//! interface mirrors the layout and moves the text around a chord to the other side. Command
//! labels and tooltips come from the Host's `Commands`: install a `Host` whose commands are
//! `KeymapCommands::new(i18n, lang)`, or the `CommandDef` labels show as written. Menu path parts
//! and scope names are looked up in the Host's catalog, except the parts [`CommandDef::own_names`]
//! marks, which show as written.
//!
//! [`Options`] sets the conflict mode, double-press recording, area tabs, the on-screen keyboard,
//! read-only rows for keys outside the catalog, the app's import and export formats, an `accept`
//! rule for which keys a command may get, a `visible` rule for which catalog entries the table
//! lists (hidden entries keep their keys and still count in conflicts), and whether the footer
//! offers Undo and Redo over the dialog's history or one button that steps the last change
//! ([`UndoButtons`]), and whether a chord pressed into a row's shortcut cell is committed at once
//! or waits there for Accept ([`CellEdit`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use craft_behavior::edit_history::Step;
use craft_keymap::{Binding, Builtins, CommandDef, CommandRef, ForeignSet, ImportOptions, Keymap, ProfileError, Profiles, Trigger};
use craft_ui::contract::{Animate as _, Bind, NoValue, Pattern, Props as _, SaveKey, ShowContainer as _};
use craft_ui::dialog::{Dialog, DialogOutput};
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::commands::Commands as _;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::{Response, Ui};

/// A plain word of the dialog as an owned string.
macro_rules! word {
    ($env:expr, $field:ident) => {
        $env.text.words().$field.as_str().to_owned()
    };
}

/// A template word of the dialog filled from `(name, value)` pairs.
macro_rules! fill {
    ($env:expr, $field:ident, $($args:tt)*) => {
        $env.text.words().$field.fill(&[$($args)*])
    };
}

mod codec;
mod hosted;
mod import_offer;
pub(crate) mod keyboard;
pub(crate) mod page;
mod pages;
pub(crate) mod recorder;
mod review;
mod rows;
mod sets;
mod state;
#[cfg(feature = "suite")]
pub(crate) mod stories;
pub mod summary;
pub(crate) mod view;
mod words;

pub use codec::ChordCodec;
pub use hosted::{HostedShortcuts, ShortcutsAnswer};
pub use import_offer::{ImportOffer, ImportOfferWords, NoOffer, OfferAnswer, OfferRecord};
pub use keyboard::KeyboardPaneStyle;
pub use page::{BindingEdit, ShortcutEdit, ShortcutsPage, ShortcutsPageOutput};
pub use pages::{DialogSnapshot, DialogTab, ReviewCode, ReviewEntry, ReviewSnapshot};
pub use recorder::{ChordRecorder, ChordRecorderStyle, RecorderOutput};
pub use state::DialogState;
pub use view::table::{ChordChipStyle, CommandRowStyle, ShortcutTableStyle};
pub use words::{ShortcutWords, kys_error_text, trigger_text};

use state::Env;
use words::Say;

/// What the dialog reports for a pass.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Outcome {
    /// Closed with OK: save `Profiles` (with sets) or `keymap.overrides()`. Also closed with Cancel after Save stored a
    /// set: the keymap and profiles are as that Save left them.
    Ok,
    /// Closed with Cancel: the keymap and profiles are back as they were when it opened. When that
    /// undid edits, `Changed` follows on the next frame.
    Cancel,
    /// An edit (for live menus and live saving). When a frame also has another outcome, such as
    /// `Import` after the Save changes prompt, `Changed` follows on the next frame.
    Changed,
    /// The user asked to import: the app opens a file of one of these formats and calls
    /// [`ShortcutsDialog::import_json`] or [`ShortcutsDialog::review_import`].
    #[non_exhaustive]
    Import {
        /// Ids of the formats the user may pick from.
        formats: Vec<&'static str>,
    },
    /// A set as craft-keymap JSON, for the app to write.
    #[non_exhaustive]
    Export {
        /// The set's name.
        name: String,
        /// The set as craft-keymap JSON.
        json: String,
    },
    /// A set in one of [`Options::export_formats`], for the app to write.
    #[non_exhaustive]
    ExportAs {
        /// The [`Format::id`] to write.
        format: &'static str,
        /// The set's name.
        name: String,
        /// The keymap with the set's overrides applied.
        keymap: Box<Keymap>,
    },
    /// The shortcut summary, for the app to show, save or print.
    #[non_exhaustive]
    Summary {
        /// The set's name.
        name: String,
        /// The summary as HTML.
        html: String,
        /// The summary as plain text.
        text: String,
    },
    /// Import answers the user gave, for the app to keep for later imports.
    #[non_exhaustive]
    Remembered {
        /// The target picked by remember key (`None`: No equivalent), feeding `ImportOptions::remembered`.
        targets: BTreeMap<String, Option<CommandRef>>,
        /// The answer for each undecided code by `key:N` / `mods:N`, feeding `ImportOptions::codes`.
        codes: BTreeMap<String, Option<String>>,
    },
}

/// What happens when a recorded chord is held by other commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConflictMode {
    /// Ask with the conflict bar: Take It, Accept and Go to Conflict, Keep Both, Cancel. Assign
    /// in the detail pane takes the chord without asking, as Steal does: the pane has already
    /// listed its holders under "Currently assigned to".
    #[default]
    Ask,
    /// Take the chord from the other commands, then say so.
    Steal,
    /// Keep both bindings, then say so.
    Keep,
}

/// How the footer offers undo in [`Layout::Table`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum UndoButtons {
    /// Undo and Redo, side by side, over the whole history of the dialog's edits.
    #[default]
    History,
    /// One button that steps the last change only: Undo reverts it and the button becomes Redo, which applies it
    /// again and turns back into Undo. Starting to record a shortcut disables it until the next change. The undo
    /// and redo keys step the same change.
    Toggle,
}

/// What a chord pressed into a row's shortcut cell in [`Layout::Table`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CellEdit {
    /// The chord is committed at once, through the conflict mode.
    #[default]
    Immediate,
    /// The chord waits in the cell, with a warning when another command holds it ([`Options::pending_note`] for a
    /// free one), and the bars offer Accept. Pressing another chord replaces it. Accept, Enter, OK, or moving to
    /// another row or cell commits it, taking it from its holders (or keeping both with [`ConflictMode::Keep`]);
    /// Escape and Undo Changes drop it. Enter and Escape are never recorded into the cell, and a chord the command
    /// can never take (reserved, or refused by [`Options::accept`]) is refused at once. Use Default on a command with
    /// one default chord puts that chord into the cell the same way: Accept gives the command its defaults, taking the
    /// chord from its holders.
    Pending,
}

/// Where the table in [`Layout::Table`] edits mouse shortcuts (click bindings, [`craft_keymap::Click`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClickCells {
    /// No column of their own: a command's clicks show among its shortcuts and are not recorded here.
    #[default]
    None,
    /// A Mouse column beside the shortcut column, whose cells record a button pressed anywhere in the window with the
    /// modifiers and one key held (at most three inputs together). A plain primary click goes on to the control under the
    /// pointer and ends the recording, except in the row of a [`Gesture`](craft_keymap::CommandKind::Gesture), whose
    /// clicks are its only shortcuts. Keys and clicks are edited separately: the shortcut column records keys, this one
    /// clicks. Delete or Backspace while recording over a click removes it when it is an alternate (not the command's
    /// first shortcut).
    Column,
}

/// An app's own Show entry.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Area {
    /// The entry's id; the dialog's `area` in `DialogSnapshot` holds it while selected.
    pub id: &'static str,
    /// The entry's text in the Show dropdown or tabs.
    pub label: &'static str,
    /// Whether a catalog entry is listed under this area.
    pub rows: fn(&CommandDef) -> bool,
    /// The command column's header while this entry is shown. `None`: the dialog's "Command".
    pub heading: Option<&'static str>,
    /// The search field's placeholder while this entry is shown. `None`: no placeholder.
    pub search_hint: Option<&'static str>,
    /// The entry lists its commands as their menus' tree: each top-level menu and each submenu is a row that opens and
    /// closes, the top-level menus closed while no search is typed, a submenu's name ending in ">", every level
    /// indented one step more, and a search opens the parents of every hit.
    pub tree: bool,
    /// The top-level menus of a tree in the order the app's menu bar shows them; a menu it leaves out, or one the user
    /// named ([`CommandDef::own_names`]), follows them in catalog order. Empty: catalog order.
    pub tree_order: &'static [&'static str],
    /// A command's place in the app's menus, smaller first: a tree lists its commands in this order, each menu where
    /// its first command comes, so menus and commands read as the menu bar shows them. `None`: catalog order.
    pub tree_rank: Option<fn(&CommandDef) -> usize>,
    /// A command's second and later shortcuts show on rows of their own below its row, with an empty command cell.
    pub key_rows: bool,
    /// Optional display rank for this area's rows. Unranked rows follow ranked rows in catalog order.
    pub order: Option<fn(&CommandDef) -> Option<usize>>,
    /// Whether command icons are shown beside labels in this area.
    pub show_icons: bool,
}

impl Area {
    /// An entry with the id `id`, shown as `label`, listing the catalog entries `rows` returns true for.
    pub const fn new(id: &'static str, label: &'static str, rows: fn(&CommandDef) -> bool) -> Self {
        Area {
            id,
            label,
            rows,
            heading: None,
            search_hint: None,
            tree: false,
            tree_order: &[],
            tree_rank: None,
            key_rows: false,
            order: None,
            show_icons: false,
        }
    }

    /// Show the catalog's optional command icons beside labels in this area.
    #[must_use]
    pub const fn with_icons(mut self) -> Self {
        self.show_icons = true;
        self
    }

    /// Show this area as a flat list sorted by a display-only rank. Equal and unranked rows retain catalog order.
    /// This does not change the keymap or other areas.
    #[must_use]
    pub const fn order_by(mut self, order: fn(&CommandDef) -> Option<usize>) -> Self {
        self.order = Some(order);
        self
    }

    /// The entry with `heading` over the command column while it is shown.
    #[must_use]
    pub const fn heading(mut self, heading: &'static str) -> Self {
        self.heading = Some(heading);
        self
    }

    /// The entry with `hint` as the search field's placeholder while it is shown.
    #[must_use]
    pub const fn search_hint(mut self, hint: &'static str) -> Self {
        self.search_hint = Some(hint);
        self
    }

    /// The entry listed as its menus' tree ([`Area::tree`]).
    #[must_use]
    pub const fn tree(mut self) -> Self {
        self.tree = true;
        self
    }

    /// The entry listed as its menus' tree, its top-level menus in the order `menus` gives ([`Area::tree_order`]).
    #[must_use]
    pub const fn tree_order(mut self, menus: &'static [&'static str]) -> Self {
        self.tree = true;
        self.tree_order = menus;
        self
    }

    /// The entry listed as its menus' tree, its commands in the order `rank` gives ([`Area::tree_rank`]).
    #[must_use]
    pub const fn tree_rank(mut self, rank: fn(&CommandDef) -> usize) -> Self {
        self.tree = true;
        self.tree_rank = Some(rank);
        self
    }

    /// The entry with each shortcut after a command's first on a row of its own ([`Area::key_rows`]).
    #[must_use]
    pub const fn key_rows(mut self) -> Self {
        self.key_rows = true;
        self
    }
}

/// A read-only row for a key outside the catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FixedRow {
    /// The group the row is listed under.
    pub group: String,
    /// The row's text.
    pub label: String,
    /// The keys as shown.
    pub keys: String,
    /// The trigger, when the row has one, so a catalog binding on it can be pointed out.
    pub chord: Option<Trigger>,
}

impl FixedRow {
    /// A row under `group` that shows `label` with the keys `keys`.
    pub fn new(group: impl Into<String>, label: impl Into<String>, keys: impl Into<String>) -> Self {
        FixedRow { group: group.into(), label: label.into(), keys: keys.into(), chord: None }
    }

    /// The trigger of the row, so a catalog binding on it can be pointed out.
    #[must_use]
    pub fn chord(mut self, chord: Trigger) -> Self {
        self.chord = Some(chord);
        self
    }
}

/// A file format an app reads or writes itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Format {
    /// The format's id, as [`Outcome::Import`] and [`Outcome::ExportAs`] report it.
    pub id: &'static str,
    /// The format's name as shown.
    pub label: &'static str,
    /// File extensions of the format, without the dot.
    pub extensions: &'static [&'static str],
}

impl Format {
    /// A format with the id `id`, shown as `label`, in files with the extensions `extensions`.
    pub const fn new(id: &'static str, label: &'static str, extensions: &'static [&'static str]) -> Self {
        Format { id, label, extensions }
    }
}

/// How the dialog arranges its body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Layout {
    /// The table of the catalog beside the detail pane.
    #[default]
    Table,
    /// Word's Customize Keyboard: a Categories list beside a Commands list, then the command's keys,
    /// the New Shortcut recorder, the holder line and the Assign and Remove buttons.
    CommandLists,
}

/// Where the on-screen keyboard pane ([`Options::keyboard`]) sits in [`Layout::Table`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyboardPlace {
    /// Under the table and the detail pane.
    #[default]
    Below,
    /// Over the table and the detail pane, across the dialog: the keyboard first, then the commands.
    Above,
    /// Over the table and the detail pane like [`Above`](Self::Above), with the keys across the dialog's whole width.
    /// The clicked key's shortcuts head the detail pane's column, beside the table, instead of standing beside the keys.
    Across,
}

/// How a key of the keyboard pane ([`Options::keyboard`]) writes the name of the command it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CapNames {
    /// On the cap's upper half, one line cut with an ellipsis; the legend on the lower half.
    #[default]
    Elided,
    /// Over the lines above the legend, which keeps the cap's last line: up to three lines, so a long name still says
    /// which command the key runs, and only a longer one ends in an ellipsis.
    Wrapped,
}

/// How a held key of the keyboard pane ([`Options::keyboard`]) and the legend's words are filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CapFill {
    /// The solid fill of the key's tone, with the ink that reads on it.
    #[default]
    Solid,
    /// Two fills only: application keys in the accent, panel or context keys in a second tone, and a key held both
    /// ways split corner to corner between the two, so a keyboard full of held keys shows no alarm colour.
    TwoTone,
}

/// How large the editable dialog opens when [`Options::size`] gives no size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DialogFit {
    /// From its content, up to the share of the window's height every dialog is capped at.
    #[default]
    Content,
    /// Across the whole window but the screen inset every layer keeps from its edges, so the keyboard and the table
    /// get the window's room.
    Window,
}

/// A rule an app adds for which bindings a command may get; `Err` carries the message shown.
pub type Accept = Box<dyn Fn(&CommandDef, &Binding) -> Result<(), String> + Send + Sync>;

/// The app's rule for the binding a chord pressed or typed for a command is stored as: the command's catalog entry
/// and the binding as given.
pub type StoredKey = Box<dyn Fn(&CommandDef, Binding) -> Binding + Send + Sync>;

/// A rule an app applies after an edit of one command: `keymap` as the edit left it, the command, and the keymap from
/// before the edit. It runs inside the edit, so Undo takes both back.
pub type AfterEdit = Box<dyn Fn(&mut Keymap, &CommandRef, &Keymap) + Send + Sync>;

/// The app's own controls under the set row ([`ShortcutsDialog::under_sets`]).
type UnderSets<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// The warning, already translated, for a free chord waiting in a shortcut cell ([`CellEdit::Pending`]); `None`
/// shows none.
pub type PendingNote = Box<dyn Fn(&CommandDef, &Binding) -> Option<String> + Send + Sync>;

/// How the dialog looks and behaves. [`Options::default`] gives the defaults noted on each field;
/// set fields on it, or with [`Options::with`].
#[non_exhaustive]
pub struct Options {
    /// The window title [`ShortcutsDialog::show`] draws and the summary's heading, already translated.
    /// `None`: the dialog's own "Keyboard Shortcuts".
    pub title: Option<String>,
    /// `None`: an editable dialog opens as [`fit`](Self::fit) says, and a read-only one at a moderate fixed size.
    /// Otherwise the dialog opens at this size, in points, until the user resizes it; a size that is not finite is
    /// ignored.
    pub size: Option<egui::Vec2>,
    /// true; false shows the table read-only with Close and Summarize. When it turns false while a question is open, the
    /// dialog drops the question unanswered.
    pub editable: bool,
    /// The name, already translated, that edits of a built-in set are saved under. `None`: the dialog's own
    /// "Custom".
    pub custom_set_name: Option<String>,
    /// Display labels for built-in shortcut sets, keyed by their stored names. Unlisted built-ins and
    /// user-created sets are displayed by name. The labels do not change profile keys or exports.
    pub builtin_set_labels: BTreeMap<String, String>,
    /// Ask.
    pub conflicts: ConflictMode,
    /// true: Keep Both is offered.
    pub allow_keep: bool,
    /// false: a recorded chord waits [`DOUBLE_PRESS`](craft_keymap::DOUBLE_PRESS) for a second press.
    pub double_press: bool,
    /// false: Backspace or Delete without modifiers removes the binding being recorded over.
    pub backspace_clears: bool,
    /// false: Enter closes nothing; true: Enter when idle is OK.
    pub enter_is_ok: bool,
    /// false: rows sort by translated label instead of catalog order.
    pub sort_by_label: bool,
    /// false: Show as tabs instead of a dropdown.
    pub area_tabs: bool,
    /// The label of the Show dropdown, or of the tab strip of [`area_tabs`](Self::area_tabs), already translated.
    /// `None`: the dialog's own "Show:".
    pub area_label: Option<String>,
    /// The app's own Show entries.
    pub areas: Vec<Area>,
    /// false: an app's own [`areas`](Self::areas) entry that lists no catalog entry is left out of Show. true: it
    /// stays in Show, and the table says that category has no commands yet. "No catalog entry" is read through
    /// [`visible`](Self::visible), so an app that hides every command of an area sees that line for a category that
    /// does have commands.
    pub keep_empty_areas: bool,
    /// false: Show lists All Commands, each menu, Tools, each panel and Other before the app's own
    /// [`areas`](Self::areas); true: it lists only the app's own entries (and Fixed Keys), and the
    /// dialog opens on the first of them.
    pub own_areas: bool,
    /// false: Show lists the built-in areas; true: in their place it lists Application and then each panel scope the
    /// keymap declares, keyed by the scope's name. Each of these lists every command: it names a context, not a group
    /// of rows, and a row's shortcut cell names the scope of each binding outside the command's own.
    pub scope_areas: bool,
    /// `None`: every catalog entry is listed. Otherwise the table, its Show entries and search
    /// list only the entries it returns true for; the others keep their bindings and still count
    /// in conflicts. The dialog asks it, and the rules of [`areas`](Self::areas), again on each pass, so
    /// a rule that reads the app's own state shows its new answer at once.
    pub visible: Option<fn(&CommandDef) -> bool>,
    /// false: the on-screen keyboard pane.
    pub keyboard: bool,
    /// [`KeyboardPlace::Below`]: where the keyboard pane sits.
    pub keyboard_place: KeyboardPlace,
    /// [`DialogFit::Content`]: how large the editable dialog opens when [`size`](Self::size) gives no size.
    pub fit: DialogFit,
    /// [`CapNames::Elided`]: how the keyboard pane's keys write their commands' names.
    pub cap_names: CapNames,
    /// [`CapFill::Solid`]: how the keyboard pane fills its held keys and the legend's words.
    pub cap_fill: CapFill,
    /// false: a reassignment's message offers its own Undo, also beside the footer's Undo and Redo (which an editable
    /// dialog has in the table layout). true: one Undo takes a reassignment back, the footer's where it has one, else
    /// the message's ([`Layout::CommandLists`], whose footer has no Undo or Redo). A read-only dialog offers no Undo.
    pub single_undo: bool,
    /// false: a Match Case checkbox beside Search, off when the dialog opens. Ticked, a row matches only when
    /// its command's name, as written or translated, contains the query with the exact case; ids, aliases,
    /// menu paths and typed shortcuts no longer match; a chord recorded by Search by key still finds its bindings.
    pub match_case: bool,
    /// Read-only rows for keys outside the catalog.
    pub fixed: Vec<FixedRow>,
    /// Formats the app can read, besides the built-in ones.
    pub import_formats: Vec<Format>,
    /// Formats the app can write, besides craft-keymap JSON.
    pub export_formats: Vec<Format>,
    /// true: Summarize is offered.
    pub summary: bool,
    /// The app's extra rule for which bindings a command may get.
    pub accept: Option<Accept>,
    /// `None`: a chord pressed or typed for a command is stored as given. Otherwise the binding it is stored as, read
    /// before the reserved-chord check, [`accept`](Self::accept) and the conflict check, which all see the stored
    /// binding (an app whose tools take single letters stores Shift+B as B). A refusal names the stored binding.
    pub stored_key: Option<StoredKey>,
    /// The app's rule after each edit of one command (a recorded or typed key, Remove, Clear, Use Default): a command
    /// that shares a shortcut with its twin takes the twin's along.
    pub after_edit: Option<AfterEdit>,
    /// [`Layout::Table`]: how the body is arranged. The keymap, the `accept` rule, the conflict mode
    /// and undo are the same in every layout.
    pub layout: Layout,
    /// [`UndoButtons::History`]: how the footer offers undo.
    pub undo: UndoButtons,
    /// [`CellEdit::Immediate`]: what a chord pressed into a row's shortcut cell does.
    pub cell_edit: CellEdit,
    /// With [`CellEdit::Pending`]: the app's warning for a free chord waiting in a shortcut cell.
    pub pending_note: Option<PendingNote>,
    /// With [`CellEdit::Pending`]: the app's warning, on its own lines under the conflict message, for a chord waiting in
    /// a shortcut cell that other commands hold; `None` (or a rule that returns `None`) adds nothing.
    pub conflict_note: Option<PendingNote>,
    /// `None`: no instructions. Otherwise this text, already translated, is shown under the table while no shortcut
    /// cell is being edited.
    pub instructions: Option<String>,
    /// [`MAX_BINDINGS`](craft_keymap::keymap::MAX_BINDINGS): the most bindings one command may hold in the dialog; a
    /// further one is refused by the dialog's too-many rule, and a full row offers no add button. A value over
    /// `MAX_BINDINGS` counts as `MAX_BINDINGS`, the keymap's own limit.
    pub bindings_per_command: usize,
    /// [`ClickCells::None`]: whether the table edits mouse shortcuts in a column of their own.
    pub clicks: ClickCells,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            title: None,
            size: None,
            editable: true,
            custom_set_name: None,
            builtin_set_labels: BTreeMap::new(),
            conflicts: ConflictMode::Ask,
            allow_keep: true,
            double_press: false,
            backspace_clears: false,
            enter_is_ok: false,
            sort_by_label: false,
            area_tabs: false,
            area_label: None,
            areas: Vec::new(),
            keep_empty_areas: false,
            own_areas: false,
            scope_areas: false,
            visible: None,
            keyboard: false,
            keyboard_place: KeyboardPlace::Below,
            fit: DialogFit::Content,
            cap_names: CapNames::Elided,
            cap_fill: CapFill::Solid,
            single_undo: false,
            match_case: false,
            fixed: Vec::new(),
            import_formats: Vec::new(),
            export_formats: Vec::new(),
            summary: true,
            accept: None,
            stored_key: None,
            after_edit: None,
            layout: Layout::Table,
            undo: UndoButtons::History,
            cell_edit: CellEdit::Immediate,
            pending_note: None,
            conflict_note: None,
            instructions: None,
            bindings_per_command: craft_keymap::keymap::MAX_BINDINGS,
            clicks: ClickCells::None,
        }
    }
}

impl Options {
    /// The most bindings one command may hold in the dialog: [`Options::bindings_per_command`], within the keymap's
    /// own limit.
    pub(crate) fn binding_cap(&self) -> usize {
        self.bindings_per_command.min(craft_keymap::keymap::MAX_BINDINGS)
    }

    /// `self` with `f` applied, for options built in one expression:
    /// `Options::default().with(|o| o.keyboard = true)`.
    pub fn with(mut self, f: impl FnOnce(&mut Options)) -> Options {
        f(&mut self);
        self
    }
}

/// The format id of craft-keymap's own JSON in [`Outcome::Import`].
pub const JSON_FORMAT: &str = "craft-keymap";

/// What [`ShortcutsDialog::show`] reports for a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct ShortcutsOutput {
    /// The dialog's response.
    pub response: Response,
    /// The pass's outcome: a closing or file outcome first, else `Changed` after an edit.
    pub outcome: Option<Outcome>,
}

impl craft_ui::contract::Outcome for ShortcutsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The Hold Shortcuts setting the dialog shows and edits.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HoldSetting {
    /// Whether hold shortcuts are on.
    pub on: bool,
    /// The delay, in seconds, before a held key counts as a hold.
    pub delay: f64,
    /// The delays the field accepts.
    pub range: RangeInclusive<f64>,
}

impl HoldSetting {
    /// Hold shortcuts `on`, holding after `delay` seconds, with the field accepting `range`.
    pub fn new(on: bool, delay: f64, range: RangeInclusive<f64>) -> Self {
        HoldSetting { on, delay, range }
    }
}

/// The dialog for one pass: what it edits, borrowed, and how it behaves.
#[must_use = "show the dialog with `show`"]
#[derive(Pattern)]
pub struct ShortcutsDialog<'a> {
    keymap: &'a mut Keymap,
    sets: Option<(&'a mut Profiles, &'a Builtins<'a>)>,
    options: Option<&'a Options>,
    tabs: Option<Box<dyn pages::TabSet + 'a>>,
    holds: Option<&'a mut HoldSetting>,
    automation_key: Option<std::sync::Arc<str>>,
    under_sets: Option<UnderSets<'a>>,
}

impl<'a> ShortcutsDialog<'a> {
    /// Keys the dialog `key` for automation: the dialog's own node.
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Shows the Hold Shortcuts switch, its delay and the explanation, and a Hold column recorded like the
    /// shortcut column. Cancel restores the setting; the app saves it on [`Outcome::Ok`].
    pub fn holds(mut self, holds: &'a mut HoldSetting) -> Self {
        self.holds = Some(holds);
        self
    }

    /// A dialog editing `keymap`; without further builder calls it has no sets and default options.
    pub fn new(keymap: &'a mut Keymap) -> Self {
        ShortcutsDialog { keymap, sets: None, options: None, tabs: None, holds: None, automation_key: None, under_sets: None }
    }

    /// The app's own controls under the set row, drawn by `draw` on each pass of the shortcuts page: a setting about
    /// the keys that the dialog does not edit itself (one the app reads at its next launch, say). They are not drawn
    /// on an app tab, during an import review or in [`Layout::CommandLists`]. The app keeps and saves what they change.
    pub fn under_sets(mut self, draw: impl FnMut(&mut Ui) + 'a) -> Self {
        self.under_sets = Some(Box::new(draw));
        self
    }

    /// Shows and edits named sets.
    pub fn sets(mut self, profiles: &'a mut Profiles, builtins: &'a Builtins<'a>) -> Self {
        self.sets = Some((profiles, builtins));
        self
    }

    /// Sets a dialog field for automation, as the user editing `search`, `area`, `command` or `pressed` would.
    /// `assign` true presses Assign.
    /// `remove` takes one of the selected command's keys as reported by [`DialogSnapshot::keys`]. `replace` takes
    /// an object with `old` in the same form and `new` as [`Trigger`] text. It preserves the old scope and keeps
    /// hold shortcuts in the Hold column. In [`ConflictMode::Ask`], a conflict leaves the old binding in place
    /// until the user confirms. Hosts can use [`ConflictMode::Steal`] or [`ConflictMode::Keep`] for immediate
    /// handling. Replacing a shortcut with an equivalent trigger leaves it alone. A replacement that changes
    /// the shortcut can be undone in one step. `pressed`, `assign`, `remove` and `replace` are refused when the
    /// user could not edit a shortcut: in a read-only dialog, while a prompt, review or recording is open, or on an
    /// app tab. `Err` says why the field was refused.
    pub fn set_json_field(self, ui: &Ui, state: &mut DialogState, field: &str, value: &serde_json::Value) -> Result<(), String> {
        self.set_field_in(&Say::of(ui), state, field, value)
    }

    fn set_field_in(self, say: &Say, state: &mut DialogState, field: &str, value: &serde_json::Value) -> Result<(), String> {
        use craft_ui::dialog::FieldRefusal;
        let rejects = || FieldRefusal::Rejects(value).message(field);
        let inactive = || FieldRefusal::Inactive.message(field);
        self.with_env(say, |env| -> Result<(), String> {
            state.begin(env);
            match field {
                "search" => state.set_query(value.as_str().ok_or_else(rejects)?.to_owned()),
                "area" => {
                    let key = value.as_str().ok_or_else(rejects)?;
                    let area = state.areas.iter().find(|area| view::area_key(&area.id) == key).map(|area| area.id.clone()).ok_or_else(rejects)?;
                    state.set_area(area);
                }
                "command" => {
                    let command = value.as_str().and_then(CommandRef::parse_key).filter(|command| env.keymap.bindable(command).is_some());
                    state.select_row(&command.ok_or_else(rejects)?);
                }
                "pressed" => {
                    if !state.can_edit(env) {
                        return Err(inactive());
                    }
                    let trigger = Trigger::parse(value.as_str().ok_or_else(rejects)?).map_err(|_| rejects())?;
                    let command = state.selected.clone().ok_or_else(inactive)?;
                    state.set_field(env, command, trigger);
                }
                "assign" => match value {
                    serde_json::Value::Bool(true) => {
                        if !state.can_edit(env) || state.field.is_none() {
                            return Err(inactive());
                        }
                        state.assign_field(env);
                        state.edit_result()?;
                    }
                    serde_json::Value::Bool(false) => {}
                    _ => return Err(rejects()),
                },
                "remove" => {
                    if !state.can_edit(env) {
                        return Err(inactive());
                    }
                    let wanted = Binding::parse(value.as_str().ok_or_else(rejects)?).map_err(|_| rejects())?;
                    let command = state.selected.clone().ok_or_else(inactive)?;
                    if !env.keymap.bindings(&command).contains(&wanted) {
                        return Err(rejects());
                    }
                    state.remove(env, &command, &wanted);
                    state.edit_result()?;
                }
                "replace" => {
                    if !state.can_edit(env) {
                        return Err(inactive());
                    }
                    let command = state.selected.clone().ok_or_else(inactive)?;
                    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str).ok_or_else(rejects);
                    let old_text = text("old")?;
                    let bindings = env.keymap.bindings(&command);
                    let mut matches = bindings.iter().filter(|binding| binding.to_string() == old_text);
                    let old = matches.next().ok_or_else(rejects)?;
                    let trigger = Trigger::parse(text("new")?).map_err(|_| rejects())?;
                    if matches.next().is_some() || trigger.is_hold() != old.trigger.is_hold() {
                        return Err(rejects());
                    }
                    let platform = env.keymap.platform();
                    let effective = trigger.effective(platform);
                    if effective == old.trigger.effective(platform) {
                        return Ok(());
                    }
                    if bindings.iter().any(|binding| binding.scope == old.scope && binding.trigger.effective(platform) == effective) {
                        return Err(rejects());
                    }
                    let new = Binding { trigger, scope: old.scope.clone() };
                    state.replace_for_automation(env, &command, old, new)?;
                }
                _ => return Err(FieldRefusal::Unknown.message(field)),
            }
            Ok(())
        })
    }

    /// Sets the dialog's [`Options`].
    pub fn options(mut self, options: &'a Options) -> Self {
        self.options = Some(options);
        self
    }

    fn with_env<R>(mut self, say: &Say, f: impl FnOnce(&mut Env<'_>) -> R) -> R {
        let fallback;
        let options = match self.options {
            Some(o) => o,
            None => {
                fallback = Options::default();
                &fallback
            }
        };
        let mut env = Env {
            keymap: self.keymap,
            sets: self.sets,
            options,
            tabs: self.tabs.as_deref_mut().map(pages::shorten),
            text: say,
            holds: self.holds,
            key: self.automation_key.clone(),
            under_sets: self.under_sets.as_deref_mut().map(state::shorten_draw),
        };
        f(&mut env)
    }

    /// A modal, resizable dialog with the body, Undo, Redo, Reset All…, Cancel and OK; the window's close is
    /// Cancel. The dialog's place and size are remembered.
    pub fn show(self, ui: &mut Ui, state: &mut DialogState) -> ShortcutsOutput {
        let say = Say::of(ui);
        let key = self.automation_key.clone();
        self.with_env(&say, |env| frame(ui, env, state, key))
    }

    /// OK, for hosts that draw their own button.
    pub fn ok(self, ui: &Ui, state: &mut DialogState) {
        self.ok_in(&Say::of(ui), state);
    }

    fn ok_in(self, say: &Say, state: &mut DialogState) {
        self.with_env(say, |env| {
            state.begin(env);
            state.ok(env);
        });
    }

    /// Cancel, for hosts that draw their own button.
    pub fn cancel(self, ui: &Ui, state: &mut DialogState) {
        self.with_env(&Say::of(ui), |env| {
            state.begin(env);
            state.cancel(env);
        });
    }

    /// Reads a craft-keymap JSON set the app loaded after [`Outcome::Import`]. With sets it becomes
    /// a new set, which is loaded; without, its overrides replace the keymap's as one undo step.
    /// Returns the set's name on success. Refused text adds no set or shortcuts and shows an error.
    /// If there are too many sets, a user set that shares its name with a new built-in can still get
    /// another name, which [`Outcome::Changed`] reports.
    pub fn import_json(self, ui: &Ui, state: &mut DialogState, text: &str) -> Result<String, ProfileError> {
        self.import_json_in(&Say::of(ui), state, text)
    }

    fn import_json_in(self, say: &Say, state: &mut DialogState, text: &str) -> Result<String, ProfileError> {
        self.with_env(say, |env| {
            state.begin(env);
            state.import_json(env, text)
        })
    }

    /// Opens the review of a foreign set the app read: what will change, what did not match and
    /// why, with suggestions to pick from. Moves the dialog to the shortcuts page when an app tab is
    /// shown, and announces the review's heading.
    pub fn review_import(self, ui: &Ui, state: &mut DialogState, set: ForeignSet, options: ImportOptions) {
        self.with_env(&Say::of(ui), |env| {
            state.begin(env);
            state.review_import(env, set, options);
            if let Some(review) = &state.review {
                let heading = env.text.words().import_set.fill(&[("set", review.name.as_str())]);
                announce(ui.ctx(), heading, Politeness::Polite);
            }
        });
    }
}

/// The width a read-only shortcuts dialog opens at, in points.
const READ_ONLY_WIDTH: f32 = 560.0;
/// The height a read-only shortcuts dialog opens at, in points.
const READ_ONLY_HEIGHT: f32 = 480.0;

/// What a footer button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Undo,
    Redo,
    /// [`UndoButtons::Toggle`]'s one button, reading Redo when `redoes`, else Undo. A footer label is fixed for its
    /// pass, so the button acts only while the last change still steps the way it reads.
    Toggle {
        redoes: bool,
    },
    ResetAll,
    Summarize,
    Ok,
    Cancel,
    /// Close in [`Layout::CommandLists`]: it answers as OK.
    Close,
}

impl Act {
    /// The button's key part under the dialog's key, by what it does: the toggling button by the way it reads. A
    /// read-only dialog's Close is its Cancel button.
    const fn part(self) -> &'static str {
        match self {
            Act::Undo | Act::Toggle { redoes: false } => "undo",
            Act::Redo | Act::Toggle { redoes: true } => "redo",
            Act::ResetAll => "resetAll",
            Act::Summarize => "summarize",
            Act::Ok => "ok",
            Act::Cancel => "cancel",
            Act::Close => "close",
        }
    }
}

/// Whether the footer shows Undo and Redo: an editable dialog in the table layout.
pub(crate) fn footer_undoes(options: &Options) -> bool {
    options.editable && options.layout != Layout::CommandLists
}

/// Whether a reassignment's message offers its own Undo: in every editable dialog, or under [`Options::single_undo`]
/// only where the footer has none. A read-only dialog's message offers none.
pub(crate) fn message_undoes(options: &Options) -> bool {
    options.editable && (!options.single_undo || !footer_undoes(options))
}

/// The footer's buttons and what each one does. Their enabled state is set after the body has run. Each button is keyed
/// by what it does under the dialog's key (`<key>.ok`, `<key>.cancel`, ...).
fn footer(env: &Env<'_>, state: &DialogState) -> (Vec<FooterButton>, Vec<Act>) {
    let mut buttons = Vec::new();
    let mut acts = Vec::new();
    // A row that orders by start places (`DialogFooterLook::Start`, `End`) keeps this order: the edit actions, then
    // Cancel and OK.
    let mut place = 0u8;
    let mut add = |act: Act, label: String, role: DialogRole, stays_open: bool| {
        buttons.push(FooterButton::new(label, role).stays_open(stays_open).key(act.part()).start_place(place));
        place = place.saturating_add(1);
        acts.push(act);
    };
    let editable = env.options.editable;
    if env.options.layout == Layout::CommandLists {
        if editable {
            add(Act::ResetAll, word!(env, reset_all_more), DialogRole::Other, true);
        }
        add(Act::Close, word!(env, close), DialogRole::Accept, false);
        return (buttons, acts);
    }
    if footer_undoes(env.options) {
        match env.options.undo {
            UndoButtons::Toggle if state.toggle_redoes() => add(Act::Toggle { redoes: true }, word!(env, redo), DialogRole::Other, true),
            UndoButtons::Toggle => add(Act::Toggle { redoes: false }, word!(env, undo), DialogRole::Other, true),
            UndoButtons::History => {
                add(Act::Undo, word!(env, undo), DialogRole::Other, true);
                add(Act::Redo, word!(env, redo), DialogRole::Other, true);
            }
        }
        add(Act::ResetAll, word!(env, reset_all_more), DialogRole::Other, true);
    }
    // With sets, Summarize… is in the set row, which a read-only dialog does not show.
    if (env.sets.is_none() || !editable) && env.options.summary {
        add(Act::Summarize, word!(env, summarize_more), DialogRole::Other, true);
    }
    if editable {
        add(Act::Cancel, word!(env, cancel), DialogRole::Cancel, false);
        add(Act::Ok, word!(env, ok), DialogRole::Accept, false);
    } else {
        add(Act::Cancel, word!(env, close), DialogRole::Cancel, false);
    }
    (buttons, acts)
}

/// What the dialog's regions share during one pass: the environment and the state.
struct Session<'s, 'e> {
    env: &'s mut Env<'e>,
    state: &'s mut DialogState,
}

/// One pass: take the keys the body does not, show the dialog, close it as the user asked, report.
fn frame(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState, key: Option<std::sync::Arc<str>>) -> ShortcutsOutput {
    state.begin_shown(env);
    if !state.is_showing() {
        return ShortcutsOutput { response: ui.response(), outcome: state.finish() };
    }
    let (buttons, acts) = footer(env, state);
    let enter = env.options.enter_is_ok && !state.modal() && !state.is_recording();
    let title = env.title();
    let mut open = true;
    // A read-only reference opens at a fixed, moderate height (production's key list scrolls inside it), not at the
    // window's; the user's own resize is still remembered.
    let reference = !env.options.editable;
    let asked = env.options.size.filter(|size| size.is_finite());
    let window = !reference && env.options.fit == DialogFit::Window;
    // The whole window, which the dialog's placement holds to the room inside the screen inset.
    let window_size = window.then(|| ui.ctx().content_rect().size());
    let size = asked.or(reference.then_some(egui::vec2(READ_ONLY_WIDTH, READ_ONLY_HEIGHT))).or(window_size);
    let session = RefCell::new(Session { env, state });
    let dialog = Dialog::new(title);
    let dialog = match key {
        Some(key) => dialog.automation_key(key),
        None => dialog,
    };
    let shown = dialog
        .resizable(true)
        .overlay(|overlay| match size {
            Some(size) => overlay.size(size),
            None => overlay,
        })
        .remember(SaveKey::new("craft_menu.shortcuts"))
        .outer_gesture(true)
        .collection_body()
        .close_on_enter(enter)
        .buttons(buttons)
        .settle_buttons(|_, buttons| {
            let guard = session.borrow();
            let (env, state) = (&*guard.env, &*guard.state);
            let idle = !state.modal();
            for (button, act) in buttons.iter_mut().zip(&acts) {
                button.set_enabled(match act {
                    Act::Undo => idle && state.can_undo(),
                    Act::Redo => idle && state.can_redo(),
                    Act::Toggle { redoes } => idle && state.can_toggle() && state.toggle_redoes() == *redoes,
                    Act::ResetAll => idle && !env.keymap.overrides().is_empty(),
                    Act::Ok | Act::Close => idle,
                    Act::Cancel => idle,
                    Act::Summarize => true,
                });
            }
        })
        // A footer button does not identify itself to the dialog's hooks, so the picked index is read after the
        // dialog ran. OK is the only button that closes: the state decides whether it may, so the dialog itself
        // never closes on it.
        .close_guard(|_, _| false)
        .opened(Bind::bound(&mut open))
        .show(ui, |ui, cx| {
            let mut guard = session.borrow_mut();
            let Session { env, state } = &mut *guard;
            let redoes = state.toggle_redoes();
            loop {
                // Each step can change what the next may do: in Toggle mode an undo turns the next step into a redo.
                let (undo, redo) = match env.options.undo {
                    UndoButtons::Toggle => (state.can_toggle() && !state.toggle_redoes(), state.can_toggle() && state.toggle_redoes()),
                    UndoButtons::History => (state.can_undo(), state.can_redo()),
                };
                let steps = env.options.editable && !state.modal();
                let (undo, redo) = (steps && undo, steps && redo);
                let Some(step) = cx.take_step(undo, redo) else { break };
                // A step queued before the last one ran is still handed over: drop it when it is no longer allowed.
                match step {
                    Step::Undo if undo => state.undo(env),
                    Step::Redo if redo => state.redo(env),
                    _ => {}
                }
            }
            // The toggling button's label was fixed before the keys flipped it: show the new one on the next pass.
            if state.toggle_redoes() != redoes {
                cx.wake_at(cx.now());
            }
            view::body(ui, cx, env, state);
            if state.change_pending() {
                cx.wake_at(cx.now());
            }
        });
    let Session { env, state } = session.into_inner();
    let DialogOutput { response, closed, picked, .. } = shown.output;
    match picked.and_then(|at| acts.get(at)) {
        Some(Act::Undo) => state.undo(env),
        Some(Act::Redo) => state.redo(env),
        Some(Act::Toggle { redoes }) if state.toggle_redoes() == *redoes => state.toggle(env),
        Some(Act::Toggle { .. }) => {}
        Some(Act::ResetAll) => state.ask_reset_all(),
        Some(Act::Summarize) => state.summarize(env),
        Some(Act::Ok | Act::Close) => state.ok(env),
        Some(Act::Cancel) | None => {}
    }
    match closed {
        Some(CloseReason::Escape) => state.escape(env),
        Some(CloseReason::Requested | CloseReason::Outside | CloseReason::FocusLeft(_)) => state.cancel(env),
        _ => {}
    }
    state.sync_set(env);
    ShortcutsOutput { response, outcome: state.finish() }
}
