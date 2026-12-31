//! A command catalog with default bindings, the user's overrides, dispatch and conflicts.

pub(crate) mod overrides;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::chord::{Chord, Click, Key, Mods, ParseError, Platform, PressKind, Trigger};
use crate::command::{CommandRef, MAX_KEY};
use crate::layout::Layout;
use crate::scope::{Active, Scope, ScopeKind, Scopes};

pub use overrides::Overrides;
pub use overrides::list as overrides_list;

/// Most commands a catalog or an [`Overrides`] holds.
pub const MAX_COMMANDS: usize = 4096;
/// Most bindings per command.
pub const MAX_BINDINGS: usize = 16;
/// Longest binding text, in bytes.
pub const MAX_BINDING_TEXT: usize = 128;
/// Most entries [`Keymap::conflicts`] returns.
pub const MAX_CONFLICTS: usize = 4096;

mod basis;
mod binding;
mod command;

pub use basis::KeymapBasis;
pub use binding::{Binding, BindingError};
pub use command::{CommandDef, CommandKind, DeleteKeys, Dispatch, ModalRule, TypingRule};

mod editing;
pub use editing::text_editing_chords;

/// What a key press runs.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Lookup {
    /// No binding matches.
    None,
    /// Run this command.
    Run(CommandRef),
    /// Tools of one group share the chord: the app picks the next one (catalog order).
    Cycle(Vec<CommandRef>),
}

/// What a press runs, by catalog position.
enum Winners {
    Run(usize),
    Cycle(Vec<usize>),
}

/// What to do with other commands that hold a chord being assigned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Policy {
    /// Remove the chord from them.
    #[default]
    Steal,
    /// Assign anyway; both keep it.
    Keep,
    /// Do not assign.
    Refuse,
}

/// A command's binding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Holder {
    /// The command holding the binding.
    pub command: CommandRef,
    /// The binding it holds.
    pub binding: Binding,
}

/// The result of an assignment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Assigned {
    /// Bindings removed from other commands ([`Policy::Steal`]).
    pub taken_from: Vec<Holder>,
    /// Bindings of other commands that now clash ([`Policy::Keep`]).
    pub clashes: Vec<Holder>,
}

/// Why an assignment was refused.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum AssignError {
    /// The catalog has no such command.
    UnknownCommand,
    /// The system takes this chord.
    Reserved(Trigger),
    /// More than [`MAX_BINDINGS`] bindings.
    TooMany,
    /// Other commands hold the chord ([`Policy::Refuse`]).
    Taken(Vec<Holder>),
    /// A scope that is neither registered in [`Scopes`] nor used by the catalog.
    UnknownScope(Scope),
    /// The change needs a new [`Overrides`] entry and it already holds [`MAX_COMMANDS`].
    Full,
    /// A binding cannot be written and read back in the overrides format.
    Unstorable {
        /// The command whose bindings cannot be saved.
        command: CommandRef,
        /// The shortcut that cannot be saved.
        trigger: Trigger,
    },
    /// A hold uses a letter, digit or punctuation key, with optional Shift and Alt. Space, Backtick, Cmd and Ctrl are
    /// excluded. The command's own default holds are accepted on any chord that is not reserved, in the scope of the
    /// default.
    NotHoldable(Trigger),
}

impl fmt::Display for AssignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssignError::UnknownCommand => f.write_str("unknown command"),
            AssignError::Reserved(t) => write!(f, "{t} is reserved by the system"),
            AssignError::TooMany => write!(f, "more than {MAX_BINDINGS} bindings"),
            AssignError::Taken(h) => write!(f, "in use by {} other command(s)", h.len()),
            AssignError::UnknownScope(s) => write!(f, "unknown scope {s}"),
            AssignError::Full => write!(f, "more than {MAX_COMMANDS} changed commands"),
            AssignError::Unstorable { command, trigger } => write!(f, "{trigger} for {} cannot be saved in its current scope", command.key()),
            AssignError::NotHoldable(t) => write!(f, "{t} cannot be held"),
        }
    }
}

impl std::error::Error for AssignError {}

/// Why loading dropped part of an [`Overrides`] entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum DropReason {
    /// The overrides key is longer than [`MAX_KEY`].
    KeyTooLong,
    /// The value is not a list of texts.
    NotAList,
    /// Items of the list that are not text.
    NotText,
    /// A binding text is longer than [`MAX_BINDING_TEXT`].
    TextTooLong,
    /// Texts past [`MAX_BINDINGS`].
    TooManyBindings,
}

/// Something wrong in the stored overrides. Load reports these instead of failing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Problem {
    /// No command in the catalog has this key; the entry is kept.
    UnknownCommand {
        /// The overrides key.
        key: String,
    },
    /// A text that does not parse; the entry keeps it.
    BadBinding {
        /// The overrides key.
        key: String,
        /// The binding text that did not parse.
        text: String,
        /// Why it did not parse.
        error: BindingError,
    },
    /// A reserved chord; not bound.
    Reserved {
        /// The overrides key.
        key: String,
        /// The binding text.
        text: String,
    },
    /// A scope that is neither registered in [`Scopes`] nor used by the catalog; not bound.
    UnknownScope {
        /// The overrides key.
        key: String,
        /// The binding text.
        text: String,
    },
    /// A hold on a chord that cannot be held ([`AssignError::NotHoldable`]); not bound.
    NotHoldable {
        /// The overrides key.
        key: String,
        /// The binding text.
        text: String,
    },
    /// Another entry names the same command; this one is ignored.
    DuplicateKey {
        /// The overrides key.
        key: String,
    },
    /// Part of an entry dropped while loading.
    Dropped {
        /// The overrides key.
        key: String,
        /// What was dropped.
        reason: DropReason,
    },
    /// Entries past [`MAX_COMMANDS`] dropped while loading.
    TooManyCommands {
        /// How many entries were dropped.
        ignored: usize,
    },
}

/// How two bindings on one chord relate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ConflictKind {
    /// Only one of the two can run.
    Clash,
    /// Both work: the nearer scope runs where it applies, the other elsewhere.
    Shadow,
}

/// Two commands on one chord.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Conflict {
    /// The effective trigger on the keymap's platform.
    pub chord: Trigger,
    /// The first command and its binding.
    pub a: (CommandRef, Binding),
    /// The second command and its binding.
    pub b: (CommandRef, Binding),
    /// How the two relate.
    pub kind: ConflictKind,
    /// Both bindings are defaults.
    pub in_defaults: bool,
}

/// A binding with its scope resolved.
type Bound = (Trigger, Scope);
type BindingWrites = Vec<(usize, Vec<Bound>)>;
type StoredBindingWrites = Vec<(usize, Vec<Bound>, Option<Vec<String>>)>;

/// Presses can start any command. Holds need a letter, digit or punctuation key, with optional Shift and Alt.
/// [`Keymap::accepts_hold`] also takes a command's default holds.
fn holdable(trigger: &Trigger) -> bool {
    match *trigger {
        Trigger::Keys { chord: Chord { mods, key }, press: PressKind::Hold } => {
            (key.is_letter() || key.is_digit() || key.is_symbol()) && key != Key::Backtick && !(mods.cmd || mods.ctrl)
        }
        _ => true,
    }
}

/// A command's bindings on one chord grouped by scope and tool group, for [`Keymap::conflicts`].
struct Group<'a> {
    scope: &'a Scope,
    /// The tool group for tools, `None` for other commands.
    tools: Option<&'a Option<String>>,
    /// (position in the chord's list, command, binding).
    items: Vec<(usize, usize, &'a Bound)>,
}

/// Two holders of one chord: their positions in the chord's list, whether they clash, and each
/// one's command and binding.
type Pair<'a> = (usize, usize, bool, (usize, &'a Bound), (usize, &'a Bound));

/// The catalog, the scope registry, the platform and the user's overrides.
#[derive(Clone, Debug)]
pub struct Keymap {
    /// Never changes once the keymap is built; a [`KeymapBasis`] shares it.
    catalog: Arc<Vec<CommandDef>>,
    keys: Vec<String>,
    index: HashMap<String, usize>,
    defaults: Vec<Vec<Bound>>,
    current: Vec<Vec<Bound>>,
    /// Effective trigger → (command, position in its `current` list), kept in step with `current`.
    by_trigger: HashMap<Trigger, BTreeSet<(usize, usize)>>,
    /// Each command's [`shown_chords`](Keymap::shown_chords), kept in step with `current`. A change to one command's
    /// bindings can shadow or free another's chord, so every change rebuilds the whole table.
    shown: Vec<Arc<[Chord]>>,
    /// How many times `shown` was built ([`Keymap::shown_builds`]).
    shown_builds: u64,
    /// The overrides entry each command reads, when it has one.
    stored: Vec<Option<String>>,
    /// Whether the overrides hold a hand-written variant of a command's key
    /// (`window.panel { "panel": "layers" }`); only loading adds them.
    variants: bool,
    /// Home and default scopes of the catalog.
    catalog_scopes: HashSet<Scope>,
    scopes: Scopes,
    platform: Platform,
    typing: TypingRule,
    delete_keys: DeleteKeys,
    reserved: Vec<Chord>,
    overrides: Overrides,
    /// Tools of different groups may share a chord ([`Keymap::with_shared_tool_keys`]).
    pub(crate) shared_tool_keys: bool,
    /// Whether hold bindings count ([`Keymap::set_holds`]).
    holds: bool,
}

impl Keymap {
    /// A keymap with default bindings. Entries past [`MAX_COMMANDS`], with a key over
    /// [`MAX_KEY`] bytes, or repeating an earlier key are left out.
    pub fn new(catalog: Vec<CommandDef>, scopes: Scopes, platform: Platform) -> Keymap {
        let mut km = Keymap {
            catalog: Arc::default(),
            keys: Vec::new(),
            index: HashMap::new(),
            defaults: Vec::new(),
            current: Vec::new(),
            by_trigger: HashMap::new(),
            shown: Vec::new(),
            shown_builds: 0,
            stored: Vec::new(),
            variants: false,
            catalog_scopes: HashSet::new(),
            scopes,
            platform,
            typing: TypingRule::default(),
            delete_keys: DeleteKeys::default(),
            reserved: Vec::new(),
            overrides: Overrides::new(),
            shared_tool_keys: false,
            holds: false,
        };
        let mut kept = Vec::with_capacity(catalog.len().min(MAX_COMMANDS));
        for b in catalog {
            let key = b.command.key();
            if kept.len() >= MAX_COMMANDS || key.len() > MAX_KEY || km.index.contains_key(&key) {
                continue;
            }
            let defaults = km.normalize(b.defaults.iter().cloned(), &b.scope);
            km.catalog_scopes.insert(b.scope.clone());
            km.catalog_scopes.extend(defaults.iter().map(|(_, s)| s.clone()));
            km.index.insert(key.clone(), kept.len());
            km.keys.push(key);
            km.current.push(defaults.clone());
            km.defaults.push(defaults);
            km.stored.push(None);
            kept.push(b);
        }
        km.catalog = Arc::new(kept);
        km.rebuild_index();
        km
    }

    /// Sets the [`TypingRule`] for presses while a text field is being typed in.
    pub fn with_typing_rule(mut self, rule: TypingRule) -> Keymap {
        self.typing = rule;
        self
    }

    /// Sets how a press of Delete or Backspace finds its binding ([`DeleteKeys`]).
    pub fn with_delete_keys(mut self, keys: DeleteKeys) -> Keymap {
        self.delete_keys = keys;
        self
    }

    /// Chords that cannot be assigned or bound, e.g. [`reserved::system`](crate::reserved::system).
    /// Without this call the keymap reserves no chord. A default binding on a reserved chord is dropped; a later call
    /// replaces the chords and brings back the defaults only the earlier ones dropped.
    pub fn with_reserved(mut self, chords: Vec<Chord>) -> Keymap {
        self.reserved = chords;
        let defaults: Vec<Vec<Bound>> = self
            .catalog
            .iter()
            .map(|b| {
                let mut list = self.normalize(b.defaults.iter().cloned(), &b.scope);
                list.retain(|(trigger, _)| !self.reserves(trigger));
                list
            })
            .collect();
        let changed = defaults != self.defaults;
        self.defaults = defaults;
        // Without overrides the bindings are the defaults: they and their index are current when none changed.
        if changed || !self.overrides.is_empty() {
            self.reload();
        }
        self
    }

    /// Loads `overrides` ([`Keymap::set_overrides`]).
    pub fn with_overrides(mut self, overrides: Overrides) -> Keymap {
        self.set_overrides(overrides);
        self
    }

    /// Replaces the user's overrides and rebuilds the bindings. Overrides equal to the held ones (the same entries)
    /// leave the bindings as they are, so an app may hand its overrides on every frame; their load notes are still
    /// the new ones.
    pub fn set_overrides(&mut self, overrides: Overrides) {
        let same = overrides == self.overrides;
        self.overrides = overrides;
        if !same {
            self.reload();
        }
    }

    /// The user's overrides.
    pub fn overrides(&self) -> &Overrides {
        &self.overrides
    }

    /// The platform the keymap was built for.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// The scope registry.
    pub fn scopes(&self) -> &Scopes {
        &self.scopes
    }

    /// The rule for presses while a text field is being typed in.
    pub fn typing_rule(&self) -> TypingRule {
        self.typing
    }

    /// How a press of Delete or Backspace finds its binding.
    pub fn delete_keys(&self) -> DeleteKeys {
        self.delete_keys
    }

    /// Every command the user can bind, in catalog order.
    pub fn catalog(&self) -> &[CommandDef] {
        &self.catalog
    }

    /// The catalog entry of `command`, if it is in the catalog.
    pub fn bindable(&self, command: &CommandRef) -> Option<&CommandDef> {
        self.find(command).map(|i| &self.catalog[i])
    }

    /// The effective bindings of a command; empty for an unknown one. A command the app runs itself
    /// ([`Dispatch::App`]) lists its bindings too, as the shortcut editor shows and edits them, though nothing here
    /// matches them.
    pub fn bindings(&self, command: &CommandRef) -> Vec<Binding> {
        self.find(command).map(|i| self.current[i].iter().filter(|b| self.counts(b)).map(|b| self.public(i, b)).collect()).unwrap_or_default()
    }

    /// The default bindings of a command; empty for an unknown one.
    pub fn default_bindings(&self, command: &CommandRef) -> Vec<Binding> {
        self.find(command).map(|i| self.defaults[i].iter().filter(|b| self.counts(b)).map(|b| self.public(i, b)).collect()).unwrap_or_default()
    }

    /// Whether `chord` is reserved, as `platform` sees chords.
    pub fn is_reserved(&self, chord: &Chord) -> bool {
        let c = chord.effective(self.platform);
        self.reserved.iter().any(|r| r.effective(self.platform) == c)
    }

    /// Whether `trigger` is on a reserved chord ([`is_reserved`](Self::is_reserved)). The system reserves no click.
    pub fn reserves(&self, trigger: &Trigger) -> bool {
        trigger.chord().is_some_and(|chord| self.is_reserved(&chord))
    }

    /// Whether bindings may use `scope`: the application, a scope registered in [`Scopes`], or a
    /// home or default scope of the catalog.
    pub fn knows_scope(&self, scope: &Scope) -> bool {
        scope.is_app() || self.scopes.knows(scope) || self.catalog_scopes.contains(scope)
    }

    /// Whether hold bindings count: off (the default) leaves them out of bindings, lookups, conflicts and
    /// summaries, though they stay in the overrides.
    pub fn set_holds(&mut self, on: bool) {
        if self.holds != on {
            self.holds = on;
            self.rebuild_index();
        }
    }

    /// Whether hold bindings count ([`Keymap::set_holds`]).
    pub fn holds(&self) -> bool {
        self.holds
    }

    /// Whether `bound` counts: a hold only while holds are on.
    fn counts(&self, bound: &Bound) -> bool {
        self.holds || !bound.0.is_hold()
    }

    /// The hold bindings of command `i` that are left out while holds are off. An edit made without seeing them keeps them.
    fn hidden(&self, i: usize) -> Vec<Bound> {
        self.current[i].iter().filter(|b| !self.counts(b)).cloned().collect()
    }

    /// The command a hold of `chord` runs where it applies, ranked as the other lookups rank.
    pub fn hold_of(&self, chord: &Chord, active: &Active<'_>) -> Option<CommandRef> {
        match self.winners(Trigger::hold(chord.effective(self.platform)), active, &[], &|_| true)?.0 {
            Winners::Run(i) => Some(self.catalog[i].command.clone()),
            Winners::Cycle(cycle) => cycle.first().map(|&i| self.catalog[i].command.clone()),
        }
    }

    /// The command `chord` (pressed twice when `double`) runs with `active` focus. A command the app runs itself
    /// ([`Dispatch::App`]) is none of them: its chords belong to the app's own key handling.
    pub fn lookup(&self, chord: &Chord, double: bool, active: &Active) -> Lookup {
        self.lookup_nested(chord, double, active, &[])
    }

    /// [`lookup`](Self::lookup) with the panels around the focused one in `outer` ([`Scopes::rank_nested`]).
    pub fn lookup_nested(&self, chord: &Chord, double: bool, active: &Active, outer: &[&str]) -> Lookup {
        self.lookup_where(chord, double, active, outer, &|_| true)
    }

    /// [`lookup_nested`](Self::lookup_nested) among the commands `accept` takes: the bindings of a command it refuses
    /// (one disabled where the press lands) are passed over, so the chord's next binding, in an outer scope, runs.
    pub fn lookup_where(&self, chord: &Chord, double: bool, active: &Active, outer: &[&str], accept: &dyn Fn(&CommandRef) -> bool) -> Lookup {
        self.ranked_lookup(chord, double, active, outer, accept).map_or(Lookup::None, |(_, lookup)| lookup)
    }

    /// [`lookup_where`](Self::lookup_where) with the rank of the scope its binding holds in ([`Scopes::rank_nested`],
    /// lower is nearer the focus); `None` when no binding matches.
    pub(crate) fn ranked_lookup(
        &self,
        chord: &Chord,
        double: bool,
        active: &Active,
        outer: &[&str],
        accept: &dyn Fn(&CommandRef) -> bool,
    ) -> Option<(u8, Lookup)> {
        let command = |i: usize| self.catalog[i].command.clone();
        let chord = chord.effective(self.platform);
        let (winners, rank) = self.winners(if double { Trigger::double(chord) } else { Trigger::single(chord) }, active, outer, accept)?;
        let lookup = match winners {
            Winners::Run(i) => Lookup::Run(command(i)),
            Winners::Cycle(cycle) => Lookup::Cycle(cycle.into_iter().map(command).collect()),
        };
        Some((rank, lookup))
    }

    /// The commands, by catalog position, that a press of the effective trigger `want` runs with `active` focus, among
    /// the commands `accept` takes, with the rank of the scope they hold in; `None` when none does.
    fn winners(&self, want: Trigger, active: &Active, outer: &[&str], accept: &dyn Fn(&CommandRef) -> bool) -> Option<(Winners, u8)> {
        let held = active.typing && want.chord().is_some_and(|chord| !self.typing.fires(&chord, self.platform));
        let holders = self.by_trigger.get(&want)?;
        // Each command's nearest rank; `holders` is in catalog order.
        let mut ranks: Vec<(usize, u8)> = Vec::new();
        for &(i, k) in holders {
            let Some(r) = self.at(i, k).and_then(|(_, s)| self.scopes.rank_nested(s, active, outer)) else { continue };
            if !accept(&self.catalog[i].command) {
                continue;
            }
            // The typing rule holds back everything except bindings of an active context (rank 0).
            if held && r != 0 {
                continue;
            }
            match ranks.last_mut() {
                Some((j, best)) if *j == i => *best = (*best).min(r),
                _ => ranks.push((i, r)),
            }
        }
        let best = ranks.iter().map(|(_, r)| *r).min()?;
        let winners: Vec<usize> = ranks.iter().filter(|(_, r)| *r == best).map(|(i, _)| *i).collect();
        let winners = match winners.as_slice() {
            [] => return None,
            [i] => Winners::Run(*i),
            [first, rest @ ..] => {
                if rest.iter().all(|j| self.same_group(*first, *j)) {
                    Winners::Cycle(winners)
                } else {
                    Winners::Run(*first)
                }
            }
        };
        Some((winners, best))
    }

    /// The chord a menu row or a button shows for `command`, where a tooltip lists all of
    /// [`shown_chords`](Self::shown_chords): its first single-press binding, one in its
    /// home scope first, that runs it. A binding runs the command when the lookup of its chord, where the binding
    /// applies (an application binding with no panel focused, a panel binding with its panel focused, a context
    /// binding with its context active), gives the command or a cycle that holds it. `None` when every binding is
    /// shadowed or the command has none. Read from a table the keymap builds when its bindings change.
    ///
    /// A command the app runs itself ([`Dispatch::App`]) shows its first single-press binding wherever it is, home
    /// scope first: nothing here matches its chords, so nothing here can shadow them.
    pub fn shown_chord(&self, command: &CommandRef) -> Option<Chord> {
        self.find(command).and_then(|i| self.shown[i].first().copied())
    }

    /// Every chord a tooltip lists for `command`: its single-press bindings that run it, by the rule of
    /// [`shown_chord`](Self::shown_chord), which is the first of them. A chord bound in two scopes is there once. Empty
    /// when every binding is shadowed or the command has none.
    pub fn shown_chords(&self, command: &CommandRef) -> Arc<[Chord]> {
        self.find(command).map(|i| Arc::clone(&self.shown[i])).unwrap_or_default()
    }

    /// How many times the keymap worked out the chords it shows ([`shown_chords`](Self::shown_chords)): once when it
    /// is built and once per change to its bindings, never per call.
    #[doc(hidden)]
    pub fn shown_builds(&self) -> u64 {
        self.shown_builds
    }

    /// [`shown_chords`](Self::shown_chords) of the command at catalog position `i`, from the bindings.
    fn shown_of(&self, i: usize) -> Arc<[Chord]> {
        let home = &self.catalog[i].scope;
        let single = || self.current[i].iter().filter_map(|(trigger, scope)| trigger.single_chord().map(|chord| (chord, scope)));
        // The app runs a command marked `Dispatch::App` on its own, so the keymap cannot tell whether a chord it also
        // binds takes the key first: it shows the command's bindings rather than dropping them as shadowed.
        let by_app = self.catalog[i].dispatch == Dispatch::App;
        let runs = |chord: Chord, scope: &Scope| {
            let name = [scope.as_str()];
            let active = match self.scopes.kind(scope) {
                ScopeKind::Application => Active::NONE,
                ScopeKind::Panel => Active::panel(name[0]),
                ScopeKind::Context => Active { panel: None, contexts: &name, typing: false },
            };
            match self.winners(Trigger::single(chord.effective(self.platform)), &active, &[], &|_| true) {
                None => false,
                Some((Winners::Run(j), _)) => j == i,
                Some((Winners::Cycle(cycle), _)) => cycle.contains(&i),
            }
        };
        let mut shown: Vec<Chord> = Vec::new();
        for (chord, scope) in single().filter(|(_, scope)| *scope == home).chain(single().filter(|(_, scope)| *scope != home)) {
            let listed = shown.iter().any(|other| other.effective(self.platform) == chord.effective(self.platform));
            if !listed && (by_app || runs(chord, scope)) {
                shown.push(chord);
            }
        }
        // The default shares one empty list, where a conversion allocates one for every command without a chord.
        if shown.is_empty() { Arc::default() } else { shown.into() }
    }

    /// Rebuilds the table of shown chords from the current bindings.
    pub(crate) fn index_shown(&mut self) {
        self.shown = (0..self.current.len()).map(|i| self.shown_of(i)).collect();
        self.shown_builds += 1;
    }

    /// The command that holds `chord` for a surface that takes the key whatever has focus (a system menu item): the
    /// command a single press runs with no panel focused (a cycle's first), else the first command in catalog order
    /// that binds it in a panel or context scope.
    pub fn holder(&self, chord: &Chord) -> Option<CommandRef> {
        match self.lookup(chord, false, &Active::NONE) {
            Lookup::Run(c) => return Some(c),
            Lookup::Cycle(cycle) => return cycle.into_iter().next(),
            Lookup::None => {}
        }
        let want = Trigger::single(chord.effective(self.platform));
        self.by_trigger.get(&want)?.iter().find(|&&(i, k)| self.at(i, k).is_some()).map(|&(i, _)| self.catalog[i].command.clone())
    }

    /// Every command a single press of `chord` is bound to, in any scope, in catalog order, each once: a caller that
    /// asks whether the press can run anything now reads each one's state.
    pub fn holders(&self, chord: &Chord) -> Vec<CommandRef> {
        let want = Trigger::single(chord.effective(self.platform));
        let mut found: Vec<usize> = Vec::new();
        for &(i, k) in self.by_trigger.get(&want).into_iter().flatten() {
            if self.at(i, k).is_some() && !found.contains(&i) {
                found.push(i);
            }
        }
        found.into_iter().map(|i| self.catalog[i].command.clone()).collect()
    }

    /// The command `click` runs with `active` focus, ranked as key lookups rank: the click as `layout` reads its held key
    /// ([`Click::normalized`]), else as pressed. Nothing else matches clicks, so the app's own pointer routing asks
    /// here for each button press it does not keep. A caller that lets a key held for something else still click asks
    /// again with the click's key left out. A command the app runs itself ([`Dispatch::App`]) is none of them.
    pub fn lookup_click(&self, layout: &Layout, click: Click, active: &Active) -> Lookup {
        let command = |i: usize| self.catalog[i].command.clone();
        let normalized = click.normalized(layout);
        let tried: &[Click] = if normalized == click { &[click] } else { &[normalized, click] };
        let found = tried.iter().find_map(|c| self.winners(Trigger::Click(c.effective(self.platform)), active, &[], &|_| true));
        match found {
            Some((Winners::Run(i), _)) => Lookup::Run(command(i)),
            Some((Winners::Cycle(cycle), _)) => Lookup::Cycle(cycle.into_iter().map(command).collect()),
            None => Lookup::None,
        }
    }

    /// Adds a binding to a command.
    pub fn assign(&mut self, command: &CommandRef, binding: Binding, policy: Policy) -> Result<Assigned, AssignError> {
        let i = self.find(command).ok_or(AssignError::UnknownCommand)?;
        let new = self.bound(i, &binding);
        if self.current[i].iter().any(|b| self.same(b, &new)) {
            return Ok(Assigned::default());
        }
        let mut list = self.current[i].clone();
        list.push(new.clone());
        let (assigned, writes) = self.plan_writes(i, list, &[new], policy)?;
        self.commit(writes)?;
        Ok(assigned)
    }

    /// Replaces all bindings of a command.
    pub fn set_bindings(&mut self, command: &CommandRef, bindings: Vec<Binding>, policy: Policy) -> Result<Assigned, AssignError> {
        let (assigned, writes) = self.plan_set_bindings(command, bindings, policy)?;
        self.commit(writes)?;
        Ok(assigned)
    }

    pub(crate) fn check_set_bindings(&self, command: &CommandRef, bindings: Vec<Binding>, policy: Policy) -> Result<(), AssignError> {
        let (_, writes) = self.plan_set_bindings(command, bindings, policy)?;
        self.prepare_writes(writes).map(|_| ())
    }

    fn plan_set_bindings(&self, command: &CommandRef, bindings: Vec<Binding>, policy: Policy) -> Result<(Assigned, BindingWrites), AssignError> {
        let i = self.find(command).ok_or(AssignError::UnknownCommand)?;
        if bindings.len() > MAX_BINDINGS {
            return Err(AssignError::TooMany);
        }
        let home = self.catalog[i].scope.clone();
        let mut list = self.normalize(bindings, &home);
        let kept: Vec<Bound> = self.hidden(i).into_iter().filter(|h| !list.iter().any(|b| self.same(b, h))).collect();
        list.extend(kept);
        let new: Vec<Bound> = list.iter().filter(|b| !self.current[i].iter().any(|c| self.same(c, b))).cloned().collect();
        self.plan_writes(i, list, &new, policy)
    }

    /// Removes one binding (matched by effective trigger and scope). `false` when the command does
    /// not have it, or when the change needs a new [`Overrides`] entry and the overrides are full
    /// ([`AssignError::Full`]); nothing changes then.
    pub fn remove(&mut self, command: &CommandRef, binding: &Binding) -> bool {
        self.try_remove(command, binding).unwrap_or(false)
    }

    /// Removes one binding and reports why an edit could not be saved. `Ok(false)` means the command did not have
    /// that binding.
    pub fn try_remove(&mut self, command: &CommandRef, binding: &Binding) -> Result<bool, AssignError> {
        let i = self.find(command).ok_or(AssignError::UnknownCommand)?;
        let gone = self.bound(i, binding);
        let before = self.current[i].len();
        let list: Vec<Bound> = self.current[i].iter().filter(|b| !self.same(b, &gone)).cloned().collect();
        if list.len() == before {
            return Ok(false);
        }
        self.commit(vec![(i, list)])?;
        Ok(true)
    }

    /// Leaves a command without shortcuts, in every scope. `false` for an unknown command, or when
    /// the overrides are full as for [`Keymap::remove`].
    pub fn clear(&mut self, command: &CommandRef) -> bool {
        let Some(i) = self.find(command) else { return false };
        let rest = self.hidden(i);
        self.commit(vec![(i, rest)]).is_ok()
    }

    /// Gives a command its default bindings back.
    pub fn reset(&mut self, command: &CommandRef) -> bool {
        let Some(i) = self.find(command) else { return false };
        // The whole entry goes, texts this build cannot use included.
        self.remove_entries(i);
        self.set_current(i, self.defaults[i].clone());
        true
    }

    /// Every command gets its defaults; unknown entries go too.
    pub fn reset_all(&mut self) {
        self.overrides.clear();
        self.reload();
    }

    /// Pairs of commands on one chord, at most [`MAX_CONFLICTS`], in chord order, then in
    /// catalog order. Tools of one group and bindings of panels that are never active together
    /// are left out; with panel fallthrough two unrelated panels on one chord tie in a third panel,
    /// which is reported as a [`ConflictKind::Shadow`].
    ///
    /// When the cap cuts a chord's pairs, the pairs kept are the first found comparing the
    /// chord's holders grouped by scope and tool group, group by group in the order each group
    /// first appears in the catalog; the kept pairs are still returned in chord order, then
    /// catalog order.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut chords: Vec<(&Trigger, &BTreeSet<(usize, usize)>)> = self.by_trigger.iter().filter(|(_, h)| h.len() > 1).collect();
        chords.sort_by_key(|(t, _)| **t);
        let mut out = Vec::new();
        for (chord, holders) in chords {
            if !self.chord_conflicts(*chord, holders, &mut out) {
                break;
            }
        }
        out
    }

    /// The conflicts [`Keymap::conflicts`] reports for one command's bindings, with that command
    /// as `a`, in the order of its bindings, then catalog order. Empty for an unknown command.
    pub fn conflicts_with(&self, command: &CommandRef) -> Vec<Conflict> {
        let Some(i) = self.find(command) else { return Vec::new() };
        let mut out = Vec::new();
        for a in self.current[i].iter().filter(|a| self.counts(a)) {
            let chord = a.0.effective(self.platform);
            let Some(holders) = self.by_trigger.get(&chord) else { continue };
            for &(j, k) in holders {
                if j == i || self.same_group(i, j) {
                    continue;
                }
                let Some(b) = self.at(j, k) else { continue };
                let Some(clash) = self.conflict_relation(&a.1, &b.1) else { continue };
                out.push(Conflict {
                    chord,
                    a: (self.catalog[i].command.clone(), self.public(i, a)),
                    b: (self.catalog[j].command.clone(), self.public(j, b)),
                    kind: if clash { ConflictKind::Clash } else { ConflictKind::Shadow },
                    in_defaults: self.defaults[i].contains(a) && self.defaults[j].contains(b),
                });
            }
        }
        out
    }

    /// What is wrong with the stored overrides: load notes, unknown commands, texts that do not
    /// parse, reserved chords, unknown scopes, chords that cannot be held, duplicate entries.
    pub fn problems(&self) -> Vec<Problem> {
        let mut out = self.overrides.load_notes().to_vec();
        for (key, texts) in self.overrides.iter() {
            let Some(i) = self.resolve_key(key) else {
                out.push(Problem::UnknownCommand { key: key.to_string() });
                continue;
            };
            if self.stored[i].as_deref() != Some(key) {
                out.push(Problem::DuplicateKey { key: key.to_string() });
                continue;
            }
            let home = &self.catalog[i].scope;
            for text in texts {
                let (key, text) = (key.to_string(), text.clone());
                match Binding::parse(&text) {
                    Err(error) => out.push(Problem::BadBinding { key, text, error }),
                    Ok(b) if self.reserves(&b.trigger) => out.push(Problem::Reserved { key, text }),
                    Ok(b) if !self.usable_scope(b.scope_or(home), home) => out.push(Problem::UnknownScope { key, text }),
                    Ok(b) if !self.accepts_hold(i, &b.trigger, b.scope_or(home)) => out.push(Problem::NotHoldable { key, text }),
                    Ok(_) => {}
                }
            }
        }
        out
    }

    /// Bindings of other commands that only one of them and `bindings` on `command` could run,
    /// leaving out tools of the same group and twins (as [`Policy::Steal`] does).
    pub(crate) fn clashing(&self, command: &CommandRef, bindings: &[Binding]) -> Vec<Holder> {
        let Some(i) = self.find(command) else { return Vec::new() };
        let new: Vec<Bound> = bindings.iter().map(|b| self.bound(i, b)).collect();
        self.clashes(i, &new).into_iter().map(|(j, b)| Holder { command: self.catalog[j].command.clone(), binding: self.public(j, &b) }).collect()
    }

    /// Whether binding `x` of command `a` and binding `y` of another command `b` clash, by the
    /// rules of [`Keymap::clashing`].
    pub(crate) fn pair_clashes(&self, a: &CommandRef, x: &Binding, b: &CommandRef, y: &Binding) -> bool {
        let (Some(i), Some(j)) = (self.find(a), self.find(b)) else { return false };
        if i == j || self.same_group(i, j) {
            return false;
        }
        let (bx, by) = (self.bound(i, x), self.bound(j, y));
        let t = bx.0.effective(self.platform);
        t == by.0.effective(self.platform) && !self.twins(i, j, t) && self.scopes.relation(&bx.1, &by.1) == Some(true)
    }

    /// Whether both commands of `conflict` have its chord among their defaults, so they share it by
    /// design and `Keymap::clashing` leaves them out.
    pub fn twins_in(&self, conflict: &Conflict) -> bool {
        let (Some(i), Some(j)) = (self.find(&conflict.a.0), self.find(&conflict.b.0)) else { return false };
        self.twins(i, j, conflict.chord)
    }

    fn find(&self, command: &CommandRef) -> Option<usize> {
        // Menu rows, tooltips and buttons ask for their chords on every frame: a command without parameters is looked
        // up without building its key.
        self.index.get(command.key_text().as_ref()).copied()
    }

    fn resolve_key(&self, key: &str) -> Option<usize> {
        self.index.get(key).or_else(|| CommandRef::parse_key(key).and_then(|c| self.index.get(&c.key()))).copied()
    }

    fn at(&self, i: usize, k: usize) -> Option<&Bound> {
        self.current.get(i).and_then(|l| l.get(k))
    }

    fn bound(&self, i: usize, binding: &Binding) -> Bound {
        (binding.trigger, binding.scope_or(&self.catalog[i].scope).clone())
    }

    fn public(&self, i: usize, (trigger, scope): &Bound) -> Binding {
        let scope = (*scope != self.catalog[i].scope).then(|| scope.clone());
        Binding { trigger: *trigger, scope }
    }

    fn same(&self, a: &Bound, b: &Bound) -> bool {
        a.1 == b.1 && a.0.effective(self.platform) == b.0.effective(self.platform)
    }

    /// Whether a stored binding of a command with home scope `home` may use `scope`.
    fn usable_scope(&self, scope: &Scope, home: &Scope) -> bool {
        scope == home || self.knows_scope(scope)
    }

    /// Resolves scopes, drops repeats and caps the count.
    fn normalize(&self, bindings: impl IntoIterator<Item = Binding>, home: &Scope) -> Vec<Bound> {
        let mut out: Vec<Bound> = Vec::new();
        for b in bindings {
            if out.len() >= MAX_BINDINGS {
                break;
            }
            let bound = (b.trigger, b.scope_or(home).clone());
            if !out.contains(&bound) {
                out.push(bound);
            }
        }
        out
    }

    fn same_group(&self, i: usize, j: usize) -> bool {
        match (&self.catalog[i].kind, &self.catalog[j].kind) {
            (CommandKind::Tool { group: a }, CommandKind::Tool { group: b }) => self.shared_tool_keys || a == b,
            _ => false,
        }
    }

    /// Both commands have `trigger` among their defaults: they share it by design.
    fn twins(&self, i: usize, j: usize, trigger: Trigger) -> bool {
        let has = |k: usize| self.defaults[k].iter().any(|(t, _)| t.effective(self.platform) == trigger);
        has(i) && has(j)
    }

    /// Bindings of other commands that only one of `new` and them could run.
    fn clashes(&self, i: usize, new: &[Bound]) -> Vec<(usize, Bound)> {
        let mut out = Vec::new();
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        for (t, s) in new {
            let t = t.effective(self.platform);
            let Some(holders) = self.by_trigger.get(&t) else { continue };
            for &(j, k) in holders {
                if j == i || self.same_group(i, j) || self.twins(i, j, t) {
                    continue;
                }
                let Some(b) = self.at(j, k) else { continue };
                if self.scopes.relation(s, &b.1) == Some(true) && seen.insert((j, k)) {
                    out.push((j, b.clone()));
                }
            }
        }
        out
    }

    /// How two scopes on one chord relate for [`Keymap::conflicts`]: [`Scopes::relation`], and with
    /// panel fallthrough two unrelated panels shadow (they tie in any third panel).
    fn conflict_relation(&self, a: &Scope, b: &Scope) -> Option<bool> {
        self.scopes.relation(a, b).or_else(|| {
            let panels = self.scopes.kind(a) == ScopeKind::Panel && self.scopes.kind(b) == ScopeKind::Panel;
            (panels && self.scopes.panel_fallthrough()).then_some(false)
        })
    }

    /// Adds the conflicts on one chord to `out`; `false` once `out` is full.
    ///
    /// The holders are grouped by scope and tool group, and only groups that relate are compared,
    /// so pairs that are left out (unrelated panels, tools of one group) cost nothing per pair.
    fn chord_conflicts(&self, chord: Trigger, holders: &BTreeSet<(usize, usize)>, out: &mut Vec<Conflict>) -> bool {
        let mut groups: Vec<Group> = Vec::new();
        let mut group_of: HashMap<(&Scope, Option<&Option<String>>), usize> = HashMap::new();
        for (pos, &(i, k)) in holders.iter().enumerate() {
            let Some(b) = self.at(i, k) else { continue };
            let tools = match &self.catalog[i].kind {
                CommandKind::Tool { group } => Some(group),
                _ => None,
            };
            let g = *group_of.entry((&b.1, tools)).or_insert_with(|| {
                groups.push(Group { scope: &b.1, tools, items: Vec::new() });
                groups.len() - 1
            });
            if let Some(group) = groups.get_mut(g) {
                group.items.push((pos, i, b));
            }
        }
        let room = MAX_CONFLICTS.saturating_sub(out.len());
        let mut found: Vec<Pair> = Vec::new();
        'groups: for (n, g) in groups.iter().enumerate() {
            for (m, h) in groups.iter().enumerate().skip(n) {
                if g.tools.is_some() && (self.shared_tool_keys && h.tools.is_some() || g.tools == h.tools) {
                    continue;
                }
                let Some(clash) = self.conflict_relation(g.scope, h.scope) else { continue };
                let same = m == n;
                for (x, &(pa, i, a)) in g.items.iter().enumerate() {
                    let rest = if same { g.items.get(x + 1..).unwrap_or_default() } else { &h.items };
                    for &(pb, j, b) in rest {
                        if i == j {
                            continue;
                        }
                        if found.len() >= room {
                            break 'groups;
                        }
                        let pair = if pa < pb { (pa, pb, clash, (i, a), (j, b)) } else { (pb, pa, clash, (j, b), (i, a)) };
                        found.push(pair);
                    }
                }
            }
        }
        found.sort_by_key(|(pa, pb, ..)| (*pa, *pb));
        for (_, _, clash, (i, a), (j, b)) in found {
            out.push(Conflict {
                chord,
                a: (self.catalog[i].command.clone(), self.public(i, a)),
                b: (self.catalog[j].command.clone(), self.public(j, b)),
                kind: if clash { ConflictKind::Clash } else { ConflictKind::Shadow },
                in_defaults: self.defaults[i].contains(a) && self.defaults[j].contains(b),
            });
        }
        out.len() < MAX_CONFLICTS
    }

    fn plan_writes(&self, i: usize, list: Vec<Bound>, new: &[Bound], policy: Policy) -> Result<(Assigned, BindingWrites), AssignError> {
        if list.len() > MAX_BINDINGS {
            return Err(AssignError::TooMany);
        }
        if let Some((t, _)) = new.iter().find(|(t, _)| self.reserves(t)) {
            return Err(AssignError::Reserved(*t));
        }
        let home = &self.catalog[i].scope;
        if let Some((_, s)) = new.iter().find(|(_, s)| !self.usable_scope(s, home)) {
            return Err(AssignError::UnknownScope(s.clone()));
        }
        if let Some((t, _)) = new.iter().find(|(t, s)| !self.accepts_hold(i, t, s)) {
            return Err(AssignError::NotHoldable(*t));
        }
        let clashes = self.clashes(i, new);
        let holders: Vec<Holder> =
            clashes.iter().map(|(j, b)| Holder { command: self.catalog[*j].command.clone(), binding: self.public(*j, b) }).collect();
        let mut done = Assigned::default();
        let mut writes = Vec::new();
        match policy {
            Policy::Refuse if !holders.is_empty() => return Err(AssignError::Taken(holders)),
            Policy::Refuse => {}
            Policy::Keep => done.clashes = holders,
            Policy::Steal => {
                let mut victims: Vec<usize> = Vec::new();
                let mut gone: HashMap<usize, Vec<&Bound>> = HashMap::new();
                for (j, b) in &clashes {
                    let list = gone.entry(*j).or_default();
                    if list.is_empty() {
                        victims.push(*j);
                    }
                    list.push(b);
                }
                for j in victims {
                    let gone = gone.get(&j).map(Vec::as_slice).unwrap_or_default();
                    let rest: Vec<Bound> = self.current[j].iter().filter(|o| !gone.contains(o)).cloned().collect();
                    writes.push((j, rest));
                }
                done.taken_from = holders;
            }
        }
        writes.push((i, list));
        Ok((done, writes))
    }

    /// Prepares all entries before replacing live or stored bindings, including commands whose bindings were taken.
    fn prepare_writes(&self, writes: BindingWrites) -> Result<StoredBindingWrites, AssignError> {
        let mut prepared = Vec::with_capacity(writes.len());
        for (i, list) in writes {
            let texts = self.store_texts(i, &list)?;
            prepared.push((i, list, texts));
        }
        let needed = prepared.iter().filter(|(i, _, texts)| self.stored[*i].is_none() && texts.is_some()).count();
        if self.overrides.len() + needed > MAX_COMMANDS {
            return Err(AssignError::Full);
        }
        Ok(prepared)
    }

    fn commit(&mut self, writes: BindingWrites) -> Result<(), AssignError> {
        for (i, list, texts) in self.prepare_writes(writes)? {
            self.remove_entries(i);
            if let Some(texts) = texts {
                self.overrides.insert(self.keys[i].clone(), texts);
                self.stored[i] = Some(self.keys[i].clone());
            }
            self.set_current(i, list);
        }
        Ok(())
    }

    /// Prepares a command's overrides, dropping the entry when its bindings equal the
    /// defaults. Texts of the old entry this build cannot use stay in it, after the bindings and up
    /// to [`MAX_BINDINGS`], unless the command is left without bindings. An entry of only such texts loads as the defaults.
    fn store_texts(&self, i: usize, list: &[Bound]) -> Result<Option<Vec<String>>, AssignError> {
        let mut kept = if list.is_empty() { Vec::new() } else { self.unusable_texts(i) };
        kept.truncate(MAX_BINDINGS.saturating_sub(list.len()));
        if kept.is_empty() && self.is_default(i, list) {
            return Ok(None);
        }
        let saved = self.stored[i].as_deref().and_then(|key| self.overrides.get(key)).unwrap_or_default();
        let mut texts = Vec::with_capacity(list.len() + kept.len());
        for bound in list {
            let binding = self.public(i, bound);
            let text = binding.to_string();
            if Binding::parse(&text).as_ref() == Ok(&binding) {
                texts.push(text);
            } else if let Some(existing) = saved.iter().find(|text| Binding::parse(text).as_ref() == Ok(&binding)) {
                texts.push(existing.clone());
            } else {
                return Err(AssignError::Unstorable { command: self.catalog[i].command.clone(), trigger: binding.trigger });
            }
        }
        texts.extend(kept);
        Ok(Some(texts))
    }

    /// Removes a command's overrides entries: the one it reads and hand-written variants of its
    /// key, which would take effect on the next load.
    fn remove_entries(&mut self, i: usize) {
        if let Some(old) = self.stored[i].take() {
            self.overrides.remove(&old);
        }
        if !self.variants {
            return;
        }
        let keys: Vec<String> = self.overrides.iter().map(|(k, _)| k).filter(|k| self.resolve_key(k) == Some(i)).map(str::to_string).collect();
        for key in keys {
            self.overrides.remove(&key);
        }
    }

    /// Whether `list` is the command's defaults, comparing effective triggers.
    fn is_default(&self, i: usize, list: &[Bound]) -> bool {
        let defaults = &self.defaults[i];
        list.len() == defaults.len() && list.iter().zip(defaults).all(|(a, b)| self.same(a, b))
    }

    /// Whether command `i` may have `trigger` in `scope`: a press, a hold that is [`holdable`], or one of the command's
    /// default holds.
    fn accepts_hold(&self, i: usize, trigger: &Trigger, scope: &Scope) -> bool {
        let is = |(t, s): &Bound| s == scope && t.effective(self.platform) == trigger.effective(self.platform);
        holdable(trigger) || self.defaults[i].iter().any(is)
    }

    /// Whether a stored binding of command `i` works here.
    fn usable(&self, i: usize, binding: &Binding) -> bool {
        let home = &self.catalog[i].scope;
        let scope = binding.scope_or(home);
        self.accepts_hold(i, &binding.trigger, scope) && !self.reserves(&binding.trigger) && self.usable_scope(scope, home)
    }

    /// The command's overrides texts as stored, when it has an entry.
    pub(crate) fn stored_texts(&self, command: &CommandRef) -> Option<&[String]> {
        let i = self.find(command)?;
        self.stored[i].as_deref().and_then(|key| self.overrides.get(key))
    }

    /// The texts of a command's overrides entry this build cannot use: a key name from a newer
    /// version, a scope this app lacks, a chord this platform reserves, a hold this command does not take.
    fn unusable_texts(&self, i: usize) -> Vec<String> {
        let Some(texts) = self.stored[i].as_deref().and_then(|key| self.overrides.get(key)) else { return Vec::new() };
        texts.iter().filter(|t| !Binding::parse(t).is_ok_and(|b| self.usable(i, &b))).cloned().collect()
    }

    fn set_current(&mut self, i: usize, list: Vec<Bound>) {
        self.unindex(i);
        if let Some(c) = self.current.get_mut(i) {
            *c = list;
        }
        self.index_command(i);
        self.index_shown();
    }

    fn index_command(&mut self, i: usize) {
        let Some(list) = self.current.get(i) else { return };
        // A command the app runs itself matches nothing here: its chords stay in the app's hands, as the raw input
        // holds them.
        if self.catalog[i].dispatch == Dispatch::App {
            return;
        }
        let holds = self.holds;
        for (k, (t, _)) in list.iter().enumerate().filter(|(_, (t, _))| holds || !t.is_hold()) {
            self.by_trigger.entry(t.effective(self.platform)).or_default().insert((i, k));
        }
    }

    fn unindex(&mut self, i: usize) {
        let Some(list) = self.current.get(i) else { return };
        for (k, (t, _)) in list.iter().enumerate() {
            let t = t.effective(self.platform);
            if let Some(holders) = self.by_trigger.get_mut(&t) {
                holders.remove(&(i, k));
                if holders.is_empty() {
                    self.by_trigger.remove(&t);
                }
            }
        }
    }

    fn rebuild_index(&mut self) {
        self.by_trigger.clear();
        for i in 0..self.current.len() {
            self.index_command(i);
        }
        self.index_shown();
    }

    /// Recomputes every command's bindings from the defaults and the overrides.
    fn reload(&mut self) {
        self.stored.iter_mut().for_each(|s| *s = None);
        self.current.clone_from(&self.defaults);
        // Exact keys first, so a canonical entry wins over a hand-written variant of it.
        let mut entries: Vec<(&str, &[String])> = self.overrides.iter().collect();
        entries.sort_by_key(|(k, _)| !self.index.contains_key(*k));
        let mut found: Vec<(usize, String, Vec<Bound>)> = Vec::new();
        let mut taken: HashSet<usize> = HashSet::new();
        self.variants = false;
        for (key, texts) in entries {
            let Some(i) = self.resolve_key(key) else { continue };
            self.variants |= !self.index.contains_key(key);
            if !taken.insert(i) {
                continue;
            }
            let home = &self.catalog[i].scope;
            let usable = texts.iter().filter_map(|t| Binding::parse(t).ok()).filter(|b| self.usable(i, b));
            let list = self.normalize(usable, home);
            // An entry none of whose texts is usable here (a key name from a newer version, a scope
            // this app lacks, a chord this platform reserves) keeps the defaults; `[]` means no
            // shortcut.
            let list = if list.is_empty() && !texts.is_empty() { self.defaults[i].clone() } else { list };
            found.push((i, key.to_string(), list));
        }
        for (i, key, list) in found {
            self.stored[i] = Some(key);
            self.current[i] = list;
        }
        self.rebuild_index();
    }
}
