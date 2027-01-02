//! MenuLevel: the rows of one menu level, their mnemonics, the active row and the open submenu.

use super::popup::MenuStep;
use crate::contract::{Component, Cx, Remember as _};
use crate::runtime::env::{AppValues, EnvValue};
use craft_behavior::NavMove;
use craft_i18n::Folder;
use craft_keymap::mnemonic::{self, Own};
use egui::{Id, IdMap, Pos2, Rangef, Rect, pos2};
use std::sync::{Arc, Mutex, PoisonError};

/// Whether the pointer at `now`, having come from `from`, heads for `submenu`: it lies inside the triangle from
/// `from` to the submenu's edge nearer to it.
#[doc(hidden)]
pub fn heads_toward(from: Pos2, now: Pos2, submenu: Rect) -> bool {
    let near = if from.x <= submenu.center().x { submenu.min.x } else { submenu.max.x };
    let (a, b) = (pos2(near, submenu.min.y), pos2(near, submenu.max.y));
    let side = |p: Pos2, q: Pos2, r: Pos2| (p.x - r.x) * (q.y - r.y) - (q.x - r.x) * (p.y - r.y);
    let (d1, d2, d3) = (side(now, from, a), side(now, a, b), side(now, b, from));
    !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
}

/// A row as it registered with its level in one pass.
struct Row {
    id: Id,
    text: String,
    /// The letter the row asks for in place of the level's pick, shown or not in its text, or that it takes none.
    own: Option<Own>,
    enabled: bool,
}

/// A row's mnemonic as the level assigned it when the user last saw the rows: the letter and its character index
/// in the row's text, none for a letter the text does not show.
struct Assigned {
    id: Id,
    mnemonic: Option<(char, Option<usize>)>,
    enabled: bool,
}

/// The one open submenu of a level.
struct OpenSubmenu {
    row: Id,
    rect: Option<Rect>,
}

/// A row's text and own letter, as the level's letters were assigned for it.
type Lettered = (String, Option<Own>);

/// A level's letters (each row's mnemonic, or none) with the folder and rows they were assigned for.
type KeptLetters = (Folder, Vec<Lettered>, Vec<Option<(char, Option<usize>)>>);

/// A row that a typed letter or a key of the menu named to run.
#[derive(Clone, Copy)]
struct PendingRun {
    row: Id,
    /// The key was an auto-repeat of a held one.
    repeat: bool,
    /// The pass the key arrived in.
    pass: u64,
}

#[derive(Default)]
struct LevelState {
    /// The rows of the pass `pass`, in the order they registered.
    now: Vec<Row>,
    pass: u64,
    /// The letters of the rows as the user last saw them, for a typed letter that arrives before this pass's rows.
    shown: Vec<Assigned>,
    /// The interface language's folder when rows get access letters; `None` on a Mac menu.
    lettered: Option<Folder>,
    keyboard: bool,
    /// A value menu: every row is a radio item.
    values: bool,
    /// The level is a context menu's, or a submenu of one, and the app hides a context menu's shortcuts.
    shortcuts_hidden: bool,
    /// How the value menu marks its current value.
    value_mark: ValueMark,
    /// The row a typed letter or a key of the menu runs, until the row takes it.
    run: Option<PendingRun>,
    close: bool,
    /// The Left or Right key a row of a top-level level left unhandled.
    step: Option<MenuStep>,
    submenu: bool,
    open_submenu: Option<OpenSubmenu>,
    active: Option<Id>,
    /// Leaving a row clears a pointer highlight, but keeps the row chosen by keys or a field.
    pointer_lead: bool,
    pointer: Option<Pos2>,
    previous_pointer: Option<Pos2>,
    /// The padding of the popup around the rows, as the menu that set the level has it.
    pad: f32,
    /// Where a menu with a scroll bar ran across in its last pass, the bar's lane included.
    width: Option<Rangef>,
    /// The last assignment of letters, with the labels and folder it was made for. Every row of a level asks for its
    /// letter in every pass, and assigning them all for each row made opening a long menu or submenu cost many times
    /// a plain row's frame: the letters are assigned again only when the labels or the folder change.
    letters: Option<KeptLetters>,
    /// The automation key the level's rows are keyed under: the menu's own, or for a submenu with none, the
    /// enclosing level's. `level_env` writes it at every run of the container, so it is never older than the pass.
    owner_key: Option<Arc<str>>,
    /// How many rows of `now`, from the first, are known to match the labels `letters` was assigned for.
    matched: usize,
    /// The shortcut width each row measured in the pass `widths_pass`, at the ideal and at the least proposal.
    widths: IdMap<[Option<f32>; 2]>,
    widths_pass: u64,
}

impl LevelState {
    fn pointer_over_submenu(&self) -> bool {
        self.open_submenu.as_ref().and_then(|open| open.rect).zip(self.pointer).is_some_and(|(rect, pointer)| rect.contains(pointer))
    }

    /// The letter of each row of this pass, in order, assigned once for these labels. A pass in which no measuring
    /// run registered the rows registers them one at a time as each row runs: while the rows so far match the start of
    /// the kept labels, the kept letters of the whole level serve, so a row gets the letter it has among all its
    /// siblings and not among the rows before it. `whole` asks for letters assigned for exactly the rows of `now`.
    fn letters(&mut self, folder: Folder, whole: bool) -> &[Option<(char, Option<usize>)>] {
        let same = match &self.letters {
            Some((kept, labels, _)) if *kept == folder && labels.len() >= self.now.len() && (!whole || labels.len() == self.now.len()) => {
                let start = self.matched.min(self.now.len());
                let rest = labels[start..].iter().zip(&self.now[start..]).all(|((text, own), row)| *text == row.text && *own == row.own);
                if rest {
                    self.matched = self.now.len();
                }
                rest
            }
            _ => false,
        };
        if !same {
            let labels: Vec<&str> = self.now.iter().map(|row| row.text.as_str()).collect();
            let own: Vec<Option<Own>> = self.now.iter().map(|row| row.own).collect();
            let assigned = mnemonic::assign_own(&labels, &own, &folder);
            self.letters = Some((folder, self.now.iter().map(|row| (row.text.clone(), row.own)).collect(), assigned));
            self.matched = self.now.len();
        }
        self.letters.as_ref().map_or(&[], |(_, _, assigned)| assigned.as_slice())
    }
}

/// The rows of one menu level: each registers its label, and the level gives every row its mnemonic from the
/// registrations of this pass. It also holds the level's one open submenu row and its active row. Rows
/// outside any menu get an inert level.
#[derive(Clone, crate::contract::MemoProps)]
#[memo_props(every_pass = "a handle to the level's state, which its rows write during the pass")]
pub(crate) struct MenuLevel {
    state: Option<Arc<Mutex<LevelState>>>,
}

impl PartialEq for MenuLevel {
    fn eq(&self, other: &Self) -> bool {
        match (&self.state, &other.state) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl std::fmt::Debug for MenuLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MenuLevel").finish_non_exhaustive()
    }
}

impl EnvValue for MenuLevel {
    fn root() -> Self {
        MenuLevel { state: None }
    }
}

/// The level's registrations, kept in the menu's shown memory so the rows of the last pass are readable now.
#[derive(Clone, Default)]
pub(crate) struct LevelMemory {
    live: Arc<Mutex<LevelState>>,
}

impl MenuLevel {
    pub(crate) fn of(memory: &LevelMemory) -> Self {
        MenuLevel { state: Some(Arc::clone(&memory.live)) }
    }

    fn with<R: Default>(&self, f: impl FnOnce(&mut LevelState) -> R) -> R {
        match &self.state {
            Some(state) => f(&mut state.lock().unwrap_or_else(PoisonError::into_inner)),
            None => R::default(),
        }
    }

    /// Starts a body run over the level. The rows of this pass register in the measuring run and again in the real
    /// run; the first row a pass registers drops the rows of the passes before.
    /// Rows get no mnemonic when `lettered` is `None`: a Mac menu has no access letters.
    fn begin(&self, submenu: bool, values: Option<ValueMark>, keyboard: bool, lettered: Option<Folder>, pointer: Option<Pos2>, pad: f32) {
        self.with(|state| {
            state.pad = pad;
            state.keyboard = keyboard;
            state.lettered = lettered;
            state.submenu = submenu;
            state.values = values.is_some();
            state.value_mark = values.unwrap_or_default();
            if state.pointer != pointer {
                state.previous_pointer = state.pointer;
                state.pointer = pointer;
            }
        });
    }

    /// Sets whether the level's rows show no shortcut for this run.
    fn set_shortcuts_hidden(&self, hidden: bool) {
        self.with(|state| state.shortcuts_hidden = hidden);
    }

    /// Sets the key the level's rows are keyed under for this run.
    fn set_owner_key(&self, key: Option<Arc<str>>) {
        self.with(|state| state.owner_key = key);
    }

    /// The automation key the level's rows are keyed under (`<owner key>.<entry key>`): the menu's own key, or for a
    /// submenu with none, the enclosing level's; `None` when no menu above has one.
    pub(crate) fn owner_key(&self) -> Option<Arc<str>> {
        self.with(|state| state.owner_key.clone())
    }

    /// Notes where a menu with a scroll bar runs across, or `None` for a menu without one.
    pub(super) fn note_width(&self, width: Option<Rangef>) {
        self.with(|state| state.width = width);
    }

    /// The rect a submenu of the row at `row` hangs from: the row grown by the popup's padding, and across the whole
    /// menu where a scroll bar stands beside the rows, so the submenu starts at the menu's edge.
    pub(super) fn submenu_frame(&self, row: Rect) -> Rect {
        let (pad, width) = self.with(|state| (state.pad, state.width));
        let mut frame = row.expand(pad);
        if let Some(width) = width {
            frame.min.x = frame.min.x.min(width.min);
            frame.max.x = frame.max.x.max(width.max);
        }
        frame
    }

    /// Starts a run of the menu. A menu whose layer shows first in this pass (`opening`: it was closed, and a closed
    /// menu does not run) drops what its last open run left for the next: the letters shown, a typed row, a close or a
    /// step not yet taken, and the open submenu and the active row, so it opens again with no submenu open. A menu
    /// that stayed open keeps them, though passes went by without it running: a memo view around it replays them.
    pub(crate) fn resume(&self, opening: bool) {
        self.with(|state| {
            if opening {
                state.now.clear();
                state.shown.clear();
                state.run = None;
                state.close = false;
                state.step = None;
                state.open_submenu = None;
                state.active = None;
                state.width = None;
                state.pointer_lead = false;
            }
        });
    }

    /// Ends a body run of pass `pass`: the rows of this pass give the letters the user sees. A pass that registered no
    /// rows shows none.
    pub(crate) fn end(&self, pass: u64) {
        self.with(|state| {
            if state.pass != pass {
                state.pass = pass;
                state.now.clear();
            }
            let letters = if let Some(folder) = state.lettered { state.letters(folder, true).to_vec() } else { vec![None; state.now.len()] };
            state.shown = state.now.iter().zip(letters).map(|(row, mnemonic)| Assigned { id: row.id, mnemonic, enabled: row.enabled }).collect();
        });
    }

    /// Registers the row `id` for the pass `pass`. A row registers several times in a pass, in the measuring run and
    /// in the real run, each time right after the one before it: the last row registered is looked at first.
    pub(super) fn register(&self, pass: u64, id: Id, text: &str, own: Option<Own>, enabled: bool) {
        self.with(|state| {
            if state.pass != pass {
                state.pass = pass;
                state.now.clear();
                state.matched = 0;
            }
            let at = match state.now.last() {
                Some(last) if last.id == id => Some(state.now.len() - 1),
                _ => state.now.iter().position(|known| known.id == id),
            };
            match at {
                Some(at) => {
                    let known = &mut state.now[at];
                    if known.text != text || known.own != own {
                        known.text = text.to_owned();
                        known.own = own;
                        state.matched = state.matched.min(at);
                    }
                    known.enabled = enabled;
                }
                None => state.now.push(Row { id, text: text.to_owned(), own, enabled }),
            }
        });
    }

    pub(super) fn mnemonic_of(&self, id: Id) -> Option<(char, Option<usize>)> {
        self.with(|state| {
            let folder = state.lettered?;
            let at = state.now.iter().rposition(|row| row.id == id)?;
            state.letters(folder, false).get(at).copied().flatten()
        })
    }

    /// The width of the shortcut of row `id` at the least proposal (`least`) or the ideal one, measured by `measure`
    /// once in the pass `pass`: a row's measure and parts ask for it several times in a pass. Outside a menu it is
    /// measured each time.
    pub(super) fn shortcut_width(&self, pass: u64, id: Id, least: bool, measure: impl FnOnce() -> f32) -> f32 {
        let Some(state) = &self.state else { return measure() };
        let kept = {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.widths_pass != pass {
                state.widths_pass = pass;
                state.widths.clear();
            }
            state.widths.get(&id).and_then(|widths| widths[usize::from(least)])
        };
        if let Some(width) = kept {
            return width;
        }
        let width = measure();
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.widths_pass == pass {
            state.widths.entry(id).or_default()[usize::from(least)] = Some(width);
        }
        width
    }

    /// The rows the user last saw with a mnemonic, the letter of each and whether the row is enabled: the enabled rows
    /// first, so a letter an enabled row shares with a greyed one runs the enabled row.
    pub(crate) fn lettered_rows(&self) -> Vec<(char, Id, bool)> {
        self.with(|state| {
            let lettered = |enabled: bool| {
                state
                    .shown
                    .iter()
                    .filter(move |row| row.enabled == enabled)
                    .filter_map(move |row| row.mnemonic.map(|(letter, _)| (letter, row.id, enabled)))
            };
            lettered(true).chain(lettered(false)).collect()
        })
    }

    /// The rows the user last saw, in menu order.
    pub(super) fn row_ids(&self) -> Vec<Id> {
        self.with(|state| state.shown.iter().map(|row| row.id).collect())
    }

    /// The enabled row a typed `letter` lands on, and whether other enabled rows hold it too: the only one that holds
    /// it, or of several the next one after the active row, from the last on to the first.
    pub(super) fn row_of_letter(&self, letter: char) -> Option<(Id, bool)> {
        self.with(|state| {
            let holds = |row: &&Assigned| row.enabled && row.mnemonic.is_some_and(|(held, _)| held == letter);
            let from = state.active.and_then(|active| state.shown.iter().position(|row| row.id == active)).map_or(0, |at| at + 1);
            let next = state.shown[from..].iter().chain(&state.shown[..from]).find(holds)?;
            Some((next.id, state.shown.iter().filter(holds).count() > 1))
        })
    }

    pub(crate) fn values(&self) -> bool {
        self.with(|state| state.values)
    }

    /// Whether the level's rows show no shortcut: a context menu's level, or a submenu of one, in an app that sets
    /// `ContextMenuShortcuts::Hidden`.
    pub(super) fn shortcuts_hidden(&self) -> bool {
        self.with(|state| state.shortcuts_hidden)
    }

    /// How the level marks its current value; the radio mark outside a value menu.
    pub(crate) fn value_mark(&self) -> ValueMark {
        self.with(|state| state.value_mark)
    }

    /// Whether the keyboard drives a menu: the mnemonics show.
    pub(super) fn keyboard(&self) -> bool {
        self.with(|state| state.keyboard)
    }

    /// The container's typed letter or key names the row `row` to run in the pass `pass`; `repeat` when the key is an
    /// auto-repeat of a held one. A repeat does not take the place of a press that named a row in the same pass, or
    /// whose row the menu still shows enabled: a row above the one that named it takes the press in the next pass. It
    /// does take the place of an earlier press whose row is gone.
    pub(crate) fn run(&self, pass: u64, row: Id, repeat: bool) {
        self.with(|state| {
            let shown = |id: Id| state.shown.iter().any(|row| row.id == id && row.enabled);
            let press_first = |pending: PendingRun| !pending.repeat && (pending.pass == pass || shown(pending.row));
            if !repeat || !state.run.is_some_and(press_first) {
                state.run = Some(PendingRun { row, repeat, pass });
            }
        });
    }

    /// Whether the row `id` runs in this pass, and whether an auto-repeat runs it.
    pub(super) fn take_run(&self, id: Id) -> Option<bool> {
        self.with(|state| {
            let repeat = state.run.filter(|pending| pending.row == id).map(|pending| pending.repeat);
            if repeat.is_some() {
                state.run = None;
            }
            repeat
        })
    }

    pub(super) fn is_submenu(&self) -> bool {
        self.with(|state| state.submenu)
    }

    pub(super) fn request_close(&self) {
        self.with(|state| state.close = true);
    }

    pub(super) fn request_step(&self, step: MenuStep) {
        self.with(|state| state.step = Some(step));
    }

    /// The Left or Right key a row of this top-level level left unhandled.
    pub(crate) fn take_step(&self) -> Option<MenuStep> {
        self.with(|state| state.step.take())
    }

    /// Whether a row asked its submenu level to close.
    pub(crate) fn take_close(&self) -> bool {
        self.with(|state| std::mem::take(&mut state.close))
    }

    /// The submenu row `id` is the level's open submenu, in place of any other. Returns whether that changed it.
    pub(super) fn open_submenu(&self, id: Id) -> bool {
        self.with(|state| {
            let changed = state.open_submenu.as_ref().map(|open| open.row) != Some(id);
            if changed {
                state.open_submenu = Some(OpenSubmenu { row: id, rect: None });
            }
            changed
        })
    }

    /// Closes the open submenu: a row that is not a submenu row rested under the pointer. Returns whether one was open.
    pub(super) fn clear_submenu(&self) -> bool {
        self.with(|state| state.open_submenu.take().is_some())
    }

    pub(super) fn submenu_open(&self, id: Id) -> bool {
        self.with(|state| state.open_submenu.as_ref().is_some_and(|open| open.row == id))
    }

    /// Whether a sibling's submenu is open in this level.
    pub(super) fn sibling_submenu_open(&self, id: Id) -> bool {
        self.with(|state| state.open_submenu.as_ref().is_some_and(|open| open.row != id))
    }

    /// The submenu of row `id` was shown at `rect`, or closed itself.
    pub(super) fn note_submenu(&self, id: Id, open: bool, rect: Rect) {
        self.with(|state| match &mut state.open_submenu {
            Some(known) if known.row == id && open => known.rect = Some(rect),
            Some(known) if known.row == id => state.open_submenu = None,
            _ => {}
        });
    }

    /// The row `id` is the level's active row. Returns whether that changed it.
    pub(super) fn activate_row(&self, id: Id) -> bool {
        self.with(|state| {
            let changed = state.active != Some(id);
            state.active = Some(id);
            state.pointer_lead = false;
            changed
        })
    }

    /// Clears the level's active row. Returns whether it had one.
    pub(super) fn clear_active(&self) -> bool {
        self.with(|state| {
            state.pointer_lead = false;
            state.active.take().is_some()
        })
    }

    /// Makes the enabled row `under` names, among the rows as the user last saw them, the active row: the row the
    /// pointer moved onto. Returns whether that changed it.
    pub(super) fn follow_pointer(&self, under: impl Fn(Id) -> bool) -> bool {
        self.with(|state| {
            let hovered = state.shown.iter().find(|row| under(row.id));
            if hovered.is_some_and(|row| !row.enabled) {
                return false;
            }
            let row = hovered.map(|row| row.id);
            // Passing over the keyboard's current row does not hand selection to the pointer.
            if state.active == row {
                return false;
            }
            // Preserve the active path while crossing the gap into a submenu.
            if row.is_none() && (!state.pointer_lead || state.open_submenu.is_some()) {
                return false;
            }
            state.active = row;
            state.pointer_lead = row.is_some();
            true
        })
    }

    pub(crate) fn active(&self) -> Option<Id> {
        self.with(|state| state.active)
    }

    /// The active row while it is enabled.
    pub(super) fn active_enabled(&self) -> Option<Id> {
        self.with(|state| state.active.filter(|active| state.shown.iter().any(|row| row.id == *active && row.enabled)))
    }

    /// Moves the active row by `mv` among the enabled rows as the user last saw them, without moving the focus (the
    /// keys of a field that drives the menu): Up and Down wrap, Home and Page Up go to the first, End and Page Down to
    /// the last. Returns whether it moved.
    pub(super) fn step_active(&self, mv: NavMove) -> bool {
        self.with(|state| {
            let rows: Vec<Id> = state.shown.iter().filter(|row| row.enabled).map(|row| row.id).collect();
            let n = rows.len();
            if n == 0 {
                return false;
            }
            let at = state.active.and_then(|active| rows.iter().position(|id| *id == active));
            let to = match mv {
                NavMove::Down | NavMove::Forward => at.map_or(0, |at| (at + 1) % n),
                NavMove::Up | NavMove::Back => at.map_or(n - 1, |at| (at + n - 1) % n),
                NavMove::Start | NavMove::PageUp => 0,
                NavMove::End | NavMove::PageDown => n - 1,
                _ => return false,
            };
            state.active = Some(rows[to]);
            state.pointer_lead = false;
            true
        })
    }

    /// The row an activation of the menu runs: the active row while it is enabled, else the first enabled row.
    pub(super) fn active_or_first(&self) -> Option<Id> {
        self.with(|state| {
            let enabled = |id: Id| state.shown.iter().any(|row| row.id == id && row.enabled);
            state.active.filter(|active| enabled(*active)).or_else(|| state.shown.iter().find(|row| row.enabled).map(|row| row.id))
        })
    }

    pub(crate) fn has_active(&self) -> bool {
        self.with(|state| state.active.is_some())
    }

    /// The logical active row and whether it should paint its active fill. A pointer in the submenu
    /// leaves the fill to the submenu's parent, even if it crossed another row on the way in.
    pub(super) fn row_activity(&self, id: Id) -> (bool, bool) {
        self.with(|state| {
            let active = state.active == Some(id);
            (active, active && (state.keyboard || !state.pointer_over_submenu()))
        })
    }

    /// Whether the user is in the open submenu of row `id`: the pointer is over it, or the keyboard has left `id` for it.
    pub(super) fn descended(&self, id: Id, focused: bool) -> bool {
        self.with(|state| {
            let Some(open) = &state.open_submenu else { return false };
            open.row == id && (state.pointer_over_submenu() || (state.keyboard && !focused))
        })
    }

    /// Whether the pointer heads for the open submenu, which is not the one of row `id`.
    pub(super) fn aimed(&self, id: Id) -> bool {
        self.with(|state| {
            let Some(OpenSubmenu { row, rect: Some(rect) }) = &state.open_submenu else { return false };
            let (Some(now), Some(from)) = (state.pointer, state.previous_pointer.or(state.pointer)) else { return false };
            *row != id && heads_toward(from, now, *rect)
        })
    }
}

/// The level a menu container puts into its body's env: the rows of the body register with it.
///
/// `context` is whether the menu is a context menu (a `Trigger::Context` opener opens it); a submenu of one is too, so
/// its rows show no shortcut either when the app hides a context menu's (`ContextMenuShortcuts::Hidden`).
pub(crate) fn level_env<C: Component>(
    cx: &Cx<'_, C>,
    values: &mut AppValues,
    submenu: bool,
    valued: bool,
    context: bool,
    pad: f32,
    rows_key: Option<Arc<str>>,
) {
    let level = MenuLevel::of(&cx.recall::<LevelMemory>());
    // The aim follows every move of the pointer while the menu shows: a tracked read.
    let pointer = crate::runtime::pointer::frame(&cx.core.ctx).pos;
    let keyboard = crate::runtime::focus::keyboard_in_menu(&cx.core.ctx);
    let marked = valued.then(|| cx.env.get::<ValueMark>());
    level.begin(submenu, marked, keyboard, (!cx.env.os().is_mac()).then(|| cx.env.folder()), pointer, pad);
    // The env here is the one around the container: a submenu reads the level of the menu it opens from.
    let owner_key = cx.core.resolved.automation_key.map(Arc::from).or(rows_key).or_else(|| cx.env.get::<MenuLevel>().owner_key());
    level.set_owner_key(owner_key);
    // The env here is the one around the container: a submenu inherits the level it opens from.
    let hidden = cx.env.get::<super::item::ContextMenuShortcuts>() == super::item::ContextMenuShortcuts::Hidden
        && (context || (submenu && cx.env.get::<MenuLevel>().shortcuts_hidden()));
    level.set_shortcuts_hidden(hidden);
    values.set(level);
}

/// How a value menu ([`Menu::values`](super::Menu::values)) marks its current value. An app sets it once at its root
/// (`RootEnv::values`); the default is the radio mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ValueMark {
    /// Every row is a radio item, and the current one carries the dot.
    #[default]
    Radio,
    /// The rows carry no mark: the current one shows the app's chosen-option fill (`list::ChosenOption`), as a
    /// listbox's chosen option does.
    Fill,
}
