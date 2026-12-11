//! `selection.json`: the suite's choice, each app's own choice, the library themes shown in the apps, and the
//! revisions apps reconcile against.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use craft_theme::{AppId, ContrastChoice, ModeChoice, MotionChoice, Selection, Size, SuiteChoice, TextSize, ThemeDef, ThemeId, ThemePair, Variants};
use serde_json::{Map, Value};

/// The `selection.json` format this crate writes. Version 1 (one theme for both modes) is read
/// too and upgraded by the next write. The `apps` and `shown` keys are additions builds that don't know them keep.
pub const SELECTION_SCHEMA_VERSION: u64 = 2;
/// Larger selection files are refused without being parsed.
pub const MAX_SELECTION_BYTES: usize = 64 * 1024;

/// `selection.json` as last read or written by this store. With feature `serde`, apps save it in
/// their preferences (`last_suite`) and pass it back with
/// [`StoreOptions::last_accepted`](crate::StoreOptions::last_accepted).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Accepted {
    /// The suite's choice, which every app shows where its own choice leaves a field unset. Empty until some app
    /// writes a choice: no file, no `suite` key, or no field in it.
    pub suite: SuiteChoice,
    /// Each app's own choice, by app id; an app with no entry follows the suite in every field. No entry is empty.
    pub apps: BTreeMap<AppId, SuiteChoice>,
    /// The library themes the user chose to show in the apps' theme menus and pages ("Show in apps"), as stored.
    /// [`shown_in_apps`](Self::shown_in_apps) adds the themes in use.
    pub shown: BTreeSet<ThemeId>,
    /// The themes the user marked as favourites, for every app. A deleted library theme leaves the set.
    pub favorites: BTreeSet<ThemeId>,
    /// The apps that have adopted the suite: each kept the look it showed before as its own choice, once
    /// ([`Store::adopt`](crate::Store::adopt)). Nothing clears the mark, so an app's own choice cleared later is never
    /// pinned again.
    pub adopted: BTreeSet<AppId>,
    /// Goes up by one with every write of `selection.json`.
    pub revision: u64,
    /// Goes up by one with every library change (import, delete).
    pub library_revision: u64,
}

/// Whose choice a change writes: the suite's, which every app follows, or one app's own.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    /// The suite's choice ("All apps"). Writing a field here also clears it from every app's own choice.
    Suite,
    /// One app's own choice, by its `AppInfo::id`.
    App(AppId),
}

impl Accepted {
    /// A state known from elsewhere, such as the copy an app keeps in its preferences.
    pub fn from_selection(suite: Selection) -> Self {
        Accepted { suite: suite.into(), ..Accepted::default() }
    }

    /// What `scope` shows before its defaults fill the rest: the suite's choice, or the app's own choice over it.
    pub fn choice(&self, scope: &Scope) -> SuiteChoice {
        match scope {
            Scope::Suite => self.suite.clone(),
            Scope::App(app) => self.apps.get(app).map_or_else(|| self.suite.clone(), |own| self.suite.with_app(own)),
        }
    }

    /// The fields `scope` itself holds: the suite's choice, or the app's own (empty when it has none).
    pub fn entry(&self, scope: &Scope) -> SuiteChoice {
        match scope {
            Scope::Suite => self.suite.clone(),
            Scope::App(app) => self.apps.get(app).cloned().unwrap_or_default(),
        }
    }

    /// The themes the suite's choice and the apps' own choices name, built-ins included, each once.
    pub fn in_use(&self) -> BTreeSet<ThemeId> {
        std::iter::once(&self.suite).chain(self.apps.values()).flat_map(theme_slots).flatten().cloned().collect()
    }

    /// Who uses the theme `id`: the suite first, then the apps by id.
    pub fn users(&self, id: &ThemeId) -> Vec<Scope> {
        let uses = |choice: &SuiteChoice| theme_slots(choice).contains(&Some(id));
        let suite = uses(&self.suite).then_some(Scope::Suite);
        suite.into_iter().chain(self.apps.iter().filter(|(_, own)| uses(own)).map(|(app, _)| Scope::App(app.clone()))).collect()
    }

    /// The library themes the apps list besides the built-ins: those shown, and every library theme in use, so an
    /// app always lists the theme it shows.
    pub fn shown_in_apps(&self) -> BTreeSet<ThemeId> {
        let in_use = self.in_use().into_iter().filter(|id| !id.is_builtin());
        self.shown.iter().cloned().chain(in_use).collect()
    }
}

/// `state` with `app`'s own choice removed: the app follows the suite in every field. Never conflicts.
pub(crate) fn follow_suite(state: &Accepted, app: &AppId) -> Accepted {
    let mut next = state.clone();
    next.apps.remove(app);
    next
}

/// What an app showed before it followed the suite, for its first start with the suite ([`Store::adopt`](crate::Store::adopt)).
/// The app keeps that look as its own choice, every field set, until the user changes it there or picks All Apps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShownBefore {
    /// The app never ran in this profile (it has no preferences file): nothing to keep, it follows the suite.
    Nothing,
    /// The app showed these fields over its defaults and ignored the suite: an app that kept its appearance in its own
    /// preferences. A field left unset is the app's default.
    Own(SuiteChoice),
    /// The app showed the suite's choice over its defaults: a build that read the suite's fields. The suite's choice
    /// is read from the file when the adoption is written.
    Suite,
}

/// `state` with `app` adopted: unchanged when `state.adopted` holds it; else `app` is marked and, unless it showed
/// [`ShownBefore::Nothing`], its own choice gets every field it showed: the fields it holds already, over what it
/// showed, over `defaults` (a choice with every field set). Never conflicts.
pub(crate) fn adopt(state: &Accepted, app: &AppId, defaults: &SuiteChoice, before: &ShownBefore) -> Accepted {
    if state.adopted.contains(app) {
        return state.clone();
    }
    let mut next = state.clone();
    next.adopted.insert(app.clone());
    let shown = match before {
        ShownBefore::Nothing => return next,
        ShownBefore::Own(fields) => fields,
        ShownBefore::Suite => &state.suite,
    };
    let own = state.entry(&Scope::App(app.clone()));
    next.apps.insert(app.clone(), defaults.with_app(shown).with_app(&own));
    next
}

/// A choice's two theme slots, light first.
pub(crate) fn theme_slots(choice: &SuiteChoice) -> [Option<&ThemeId>; 2] {
    [choice.theme_light.as_ref(), choice.theme_dark.as_ref()]
}

/// The fields of a choice the user changed, written to a [`Scope`]. Only these are written; the fields it leaves
/// out keep what `selection.json` holds, chosen or not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectionChange {
    /// The light-mode theme.
    pub theme_light: Option<ThemeId>,
    /// The dark-mode theme.
    pub theme_dark: Option<ThemeId>,
    /// Light, dark or follow the system.
    pub mode: Option<ModeChoice>,
    /// The contrast level.
    pub contrast: Option<ContrastChoice>,
    /// The motion preference.
    pub motion: Option<MotionChoice>,
    /// The interface density.
    pub size: Option<Size>,
    /// The text size step.
    pub text_size: Option<TextSize>,
}

impl SelectionChange {
    /// A change of the light-mode theme only.
    pub fn theme_light(theme: ThemeId) -> Self {
        SelectionChange { theme_light: Some(theme), ..SelectionChange::default() }
    }

    /// A change of the dark-mode theme only.
    pub fn theme_dark(theme: ThemeId) -> Self {
        SelectionChange { theme_dark: Some(theme), ..SelectionChange::default() }
    }

    /// Both theme slots.
    pub fn themes(pair: ThemePair) -> Self {
        SelectionChange { theme_light: Some(pair.light), theme_dark: Some(pair.dark), ..SelectionChange::default() }
    }

    /// The user picked `theme`: both slots if it has both variants, else its own mode's slot, as
    /// [`SuiteChoice::pick_theme`].
    pub fn pick_theme(theme: &ThemeDef) -> Self {
        let id = || Some(theme.id.clone());
        match theme.variants {
            Variants::Both => SelectionChange { theme_light: id(), theme_dark: id(), ..SelectionChange::default() },
            Variants::LightOnly => SelectionChange { theme_light: id(), ..SelectionChange::default() },
            Variants::DarkOnly => SelectionChange { theme_dark: id(), ..SelectionChange::default() },
        }
    }

    /// Use of the theme `id` in the light slot, the dark slot or both: the one change every Use in (the Library, the
    /// Theme menu, the agent command) writes.
    pub fn use_modes(id: ThemeId, light: bool, dark: bool) -> Self {
        SelectionChange { theme_light: light.then(|| id.clone()), theme_dark: dark.then_some(id), ..SelectionChange::default() }
    }

    /// Use of the theme `id` in every mode `variants` says it has.
    pub fn use_theme(id: ThemeId, variants: Variants) -> Self {
        Self::use_modes(id, variants != Variants::DarkOnly, variants != Variants::LightOnly)
    }

    /// A change of the mode only.
    pub fn mode(mode: ModeChoice) -> Self {
        SelectionChange { mode: Some(mode), ..SelectionChange::default() }
    }

    /// A change of the contrast only.
    pub fn contrast(contrast: ContrastChoice) -> Self {
        SelectionChange { contrast: Some(contrast), ..SelectionChange::default() }
    }

    /// A change of the motion preference only.
    pub fn motion(motion: MotionChoice) -> Self {
        SelectionChange { motion: Some(motion), ..SelectionChange::default() }
    }

    /// A change of the size only.
    pub fn size(size: Size) -> Self {
        SelectionChange { size: Some(size), ..SelectionChange::default() }
    }

    /// A change of the text size only.
    pub fn text_size(text_size: TextSize) -> Self {
        SelectionChange { text_size: Some(text_size), ..SelectionChange::default() }
    }

    /// Every field, for a control that sets the whole selection. After a conflict, "Apply mine"
    /// resends the original change (returned in the conflict) with the disk state as base.
    pub fn whole(selection: Selection) -> Self {
        SelectionChange {
            theme_light: Some(selection.theme.light),
            theme_dark: Some(selection.theme.dark),
            mode: Some(selection.mode),
            contrast: Some(selection.contrast),
            motion: Some(selection.motion),
            size: Some(selection.size),
            text_size: Some(selection.text_size),
        }
    }

    /// This change as a pick that shows what it picks: when `mode` is fixed to Light or Dark and the change fills
    /// only the other mode's theme slot, it also switches the mode to that other mode. Under Sync with system, or
    /// when the change fills the slot of the fixed mode, the mode stays. The theme rows of the Appearance menu and a
    /// click in the Appearance group's theme list pick this way.
    pub fn showing(self, mode: ModeChoice) -> Self {
        let switch = match mode {
            ModeChoice::Light if self.theme_light.is_none() && self.theme_dark.is_some() => Some(ModeChoice::Dark),
            ModeChoice::Dark if self.theme_dark.is_none() && self.theme_light.is_some() => Some(ModeChoice::Light),
            _ => None,
        };
        match switch {
            Some(mode) => self.then(SelectionChange::mode(mode)),
            None => self,
        }
    }

    /// This change followed by `later`: `later`'s fields replace this one's where set.
    pub fn then(self, later: SelectionChange) -> Self {
        SelectionChange {
            theme_light: later.theme_light.or(self.theme_light),
            theme_dark: later.theme_dark.or(self.theme_dark),
            mode: later.mode.or(self.mode),
            contrast: later.contrast.or(self.contrast),
            motion: later.motion.or(self.motion),
            size: later.size.or(self.size),
            text_size: later.text_size.or(self.text_size),
        }
    }

    /// Whether no field is set.
    pub fn is_empty(&self) -> bool {
        *self == SelectionChange::default()
    }

    /// `choice` with this change applied: what the app shows until the write returns.
    pub fn applied_to(&self, choice: &SuiteChoice) -> SuiteChoice {
        SuiteChoice {
            theme_light: self.theme_light.clone().or_else(|| choice.theme_light.clone()),
            theme_dark: self.theme_dark.clone().or_else(|| choice.theme_dark.clone()),
            mode: self.mode.or(choice.mode),
            contrast: self.contrast.or(choice.contrast),
            motion: self.motion.or(choice.motion),
            size: self.size.or(choice.size),
            text_size: self.text_size.or(choice.text_size),
        }
    }

    /// The themes this change picks, light slot first.
    pub(crate) fn picked(&self) -> impl Iterator<Item = &ThemeId> {
        self.theme_light.iter().chain(&self.theme_dark)
    }

    /// `choice` without the fields this change sets.
    fn cleared_from(&self, choice: &SuiteChoice) -> SuiteChoice {
        fn keep<T: Clone>(changed: bool, value: &Option<T>) -> Option<T> {
            if changed { None } else { value.clone() }
        }
        SuiteChoice {
            theme_light: keep(self.theme_light.is_some(), &choice.theme_light),
            theme_dark: keep(self.theme_dark.is_some(), &choice.theme_dark),
            mode: keep(self.mode.is_some(), &choice.mode),
            contrast: keep(self.contrast.is_some(), &choice.contrast),
            motion: keep(self.motion.is_some(), &choice.motion),
            size: keep(self.size.is_some(), &choice.size),
            text_size: keep(self.text_size.is_some(), &choice.text_size),
        }
    }
}

/// The state to write, from `base` (the state the caller's change was made on), what is on disk now and the change to
/// `scope`'s choice; `disk`'s revisions are kept. `None` is a conflict.
///
/// Each field of the scope's choice merges as [`merge`] says. A suite change also clears the fields it sets from every
/// app's own choice, so "All apps" reaches every app. A library theme the change picks becomes shown in the apps.
pub(crate) fn merge_scoped(base: &Accepted, disk: &Accepted, scope: &Scope, change: &SelectionChange) -> Option<Accepted> {
    let merged = merge(&base.entry(scope), &disk.entry(scope), change)?;
    let mut next = disk.clone();
    match scope {
        Scope::Suite => {
            next.suite = merged;
            next.apps = next.apps.iter().map(|(app, own)| (app.clone(), change.cleared_from(own))).filter(|(_, own)| !own.is_empty()).collect();
        }
        Scope::App(app) if merged.is_empty() => {
            next.apps.remove(app);
        }
        Scope::App(app) => {
            next.apps.insert(app.clone(), merged);
        }
    }
    next.shown.extend(change.picked().filter(|id| !id.is_builtin()).cloned());
    Some(next)
}

/// The choice to write, from `base` (the state the caller's change was made on), what is on
/// disk now and the change, for one scope's choice. `None` is a conflict.
///
/// A field the change leaves alone keeps disk's value, chosen or not, and never conflicts. A
/// changed field conflicts only when disk holds a chosen value other than mine and base's:
/// another app chose that field after the caller's read. A field unchosen on disk takes mine.
/// Each theme slot is a field of its own.
pub(crate) fn merge(base: &SuiteChoice, disk: &SuiteChoice, change: &SelectionChange) -> Option<SuiteChoice> {
    Some(SuiteChoice {
        theme_light: merge_field(base.theme_light.as_ref(), disk.theme_light.as_ref(), change.theme_light.as_ref())?,
        theme_dark: merge_field(base.theme_dark.as_ref(), disk.theme_dark.as_ref(), change.theme_dark.as_ref())?,
        mode: merge_field(base.mode.as_ref(), disk.mode.as_ref(), change.mode.as_ref())?,
        contrast: merge_field(base.contrast.as_ref(), disk.contrast.as_ref(), change.contrast.as_ref())?,
        motion: merge_field(base.motion.as_ref(), disk.motion.as_ref(), change.motion.as_ref())?,
        size: merge_field(base.size.as_ref(), disk.size.as_ref(), change.size.as_ref())?,
        text_size: merge_field(base.text_size.as_ref(), disk.text_size.as_ref(), change.text_size.as_ref())?,
    })
}

fn merge_field<T: PartialEq + Clone>(base: Option<&T>, disk: Option<&T>, mine: Option<&T>) -> Option<Option<T>> {
    match mine {
        Some(mine) if disk.is_some() && disk != Some(mine) && disk != base => None,
        Some(mine) => Some(Some(mine.clone())),
        None => Some(disk.cloned()),
    }
}

/// The counters of a damaged `selection.json` that still parses as JSON, so the write that
/// replaces it never moves them backwards; `base` stands in for everything else.
pub(crate) fn salvage(bytes: Option<&[u8]>, base: &Accepted) -> Accepted {
    let value = bytes.and_then(|b| serde_json::from_slice::<Value>(b).ok());
    let counter = |key: &str| value.as_ref().and_then(|v| v.get(key)).and_then(Value::as_u64).unwrap_or(0);
    Accepted {
        revision: counter("revision").max(base.revision),
        library_revision: counter("library_revision").max(base.library_revision),
        ..base.clone()
    }
}

/// Why `selection.json` couldn't be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionError {
    /// Not JSON, not an object, or a known key with a value of the wrong type.
    Corrupt(String),
    /// Written by a newer build; never overwritten.
    TooNew {
        /// The schema version the file declares.
        schema_version: u64,
    },
    /// The file is larger than the store reads.
    TooLarge {
        /// The file's length in bytes.
        len: usize,
    },
}

/// A parsed `selection.json`: the known fields and the whole object, so that keys this build
/// doesn't know are written back.
#[derive(Clone, Debug, Default)]
pub(crate) struct SelectionDoc {
    pub raw: Map<String, Value>,
    pub accepted: Accepted,
}

pub(crate) fn parse_selection(bytes: &[u8]) -> Result<SelectionDoc, SelectionError> {
    if bytes.len() > MAX_SELECTION_BYTES {
        return Err(SelectionError::TooLarge { len: bytes.len() });
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let value: Value = serde_json::from_slice(bytes).map_err(|e| SelectionError::Corrupt(e.to_string()))?;
    let Value::Object(raw) = value else {
        return Err(corrupt("not a JSON object"));
    };
    let version = match raw.get("schema_version").and_then(Value::as_u64) {
        Some(v @ 1..=SELECTION_SCHEMA_VERSION) => v,
        Some(v) if v > SELECTION_SCHEMA_VERSION => return Err(SelectionError::TooNew { schema_version: v }),
        _ => return Err(corrupt("\"schema_version\" is missing or not 1 or 2")),
    };
    let revision = counter(&raw, "revision")?;
    let library_revision = counter(&raw, "library_revision")?;
    let suite = match raw.get("suite") {
        None | Some(Value::Null) => SuiteChoice::default(),
        Some(Value::Object(suite)) => parse_choice(suite, version, "suite")?,
        Some(_) => return Err(corrupt("\"suite\" is not an object")),
    };
    let mut apps = BTreeMap::new();
    match raw.get("apps") {
        None | Some(Value::Null) => {}
        Some(Value::Object(entries)) => {
            for (key, entry) in entries {
                let at = format!("apps.{key}");
                let app = AppId::parse(key).map_err(|e| corrupt(&format!("\"{at}\": {e}")))?;
                let Value::Object(entry) = entry else { return Err(corrupt(&format!("\"{at}\" is not an object"))) };
                let own = parse_choice(entry, version, &at)?;
                if !own.is_empty() {
                    apps.insert(app, own);
                }
            }
        }
        Some(_) => return Err(corrupt("\"apps\" is not an object")),
    }
    // A file no build with "Show in apps" wrote shows the suite's library themes, the ones in use until then.
    let shown = match raw.get("shown") {
        None | Some(Value::Null) => theme_slots(&suite).into_iter().flatten().filter(|id| !id.is_builtin()).cloned().collect(),
        Some(Value::Array(ids)) => ids
            .iter()
            .map(|id| id.as_str().ok_or_else(|| corrupt("\"shown\" holds a value that is not a string")).and_then(|s| theme_id(s, "shown")))
            .filter(|id| !id.as_ref().is_ok_and(ThemeId::is_builtin))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(corrupt("\"shown\" is not a list")),
    };
    let favorites = match raw.get("favorites") {
        None | Some(Value::Null) => BTreeSet::new(),
        Some(Value::Array(ids)) => ids
            .iter()
            .map(|id| id.as_str().ok_or_else(|| corrupt("\"favorites\" holds a value that is not a string")).and_then(|s| theme_id(s, "favorites")))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(corrupt("\"favorites\" is not a list")),
    };
    let adopted = match raw.get("adopted") {
        None | Some(Value::Null) => BTreeSet::new(),
        Some(Value::Array(ids)) => ids
            .iter()
            .map(|id| {
                let id = id.as_str().ok_or_else(|| corrupt("\"adopted\" holds a value that is not a string"))?;
                AppId::parse(id).map_err(|e| corrupt(&format!("\"adopted\": {e}")))
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(corrupt("\"adopted\" is not a list")),
    };
    Ok(SelectionDoc { accepted: Accepted { suite, apps, shown, favorites, adopted, revision, library_revision }, raw })
}

fn counter(raw: &Map<String, Value>, key: &str) -> Result<u64, SelectionError> {
    match raw.get(key) {
        None => Ok(0),
        Some(v) => v.as_u64().ok_or_else(|| corrupt(&format!("\"{key}\" is not a whole number"))),
    }
}

/// The choice at `at` (`suite` or `apps.<id>`). Version 1 has one theme id for both modes; version 2 an object with
/// a `light` and a `dark` slot, each optional.
fn parse_choice(choice: &Map<String, Value>, version: u64, at: &str) -> Result<SuiteChoice, SelectionError> {
    let (theme_light, theme_dark) = match choice.get("theme") {
        None | Some(Value::Null) => (None, None),
        Some(Value::String(s)) if version == 1 => {
            let id = theme_id(s, &format!("{at}.theme"))?;
            (Some(id.clone()), Some(id))
        }
        Some(_) if version == 1 => return Err(corrupt(&format!("\"{at}.theme\" is not a string"))),
        Some(Value::Object(pair)) => (theme_slot(pair, at, "light")?, theme_slot(pair, at, "dark")?),
        Some(_) => return Err(corrupt(&format!("\"{at}.theme\" is not an object"))),
    };
    Ok(SuiteChoice {
        theme_light,
        theme_dark,
        mode: choice_field(choice, at, "mode", &MODES)?,
        contrast: choice_field(choice, at, "contrast", &CONTRASTS)?,
        motion: choice_field(choice, at, "motion", &MOTIONS)?,
        size: choice_field(choice, at, "size", &SIZES)?,
        text_size: choice_field(choice, at, "text_size", &TEXT_SIZES_READ)?,
    })
}

fn theme_slot(pair: &Map<String, Value>, at: &str, key: &str) -> Result<Option<ThemeId>, SelectionError> {
    match pair.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => theme_id(s, &format!("{at}.theme.{key}")).map(Some),
        Some(_) => Err(corrupt(&format!("\"{at}.theme.{key}\" is not a string"))),
    }
}

fn theme_id(s: &str, at: &str) -> Result<ThemeId, SelectionError> {
    ThemeId::parse(s).map_err(|e| corrupt(&format!("\"{at}\": {e}")))
}

/// Each choice's name in the file, as craft-theme's serde writes it.
const MODES: [(ModeChoice, &str); 3] = [(ModeChoice::System, "system"), (ModeChoice::Light, "light"), (ModeChoice::Dark, "dark")];
const CONTRASTS: [(ContrastChoice, &str); 3] =
    [(ContrastChoice::System, "system"), (ContrastChoice::Standard, "standard"), (ContrastChoice::High, "high")];
const MOTIONS: [(MotionChoice, &str); 3] = [(MotionChoice::System, "system"), (MotionChoice::Full, "full"), (MotionChoice::Reduced, "reduced")];
const SIZES: [(Size, &str); 2] = [(Size::Compact, "compact"), (Size::Comfortable, "comfortable")];
const TEXT_SIZES: [(TextSize, &str); 4] =
    [(TextSize::Tiny, "tiny"), (TextSize::Small, "small"), (TextSize::Medium, "medium"), (TextSize::Large, "large")];
/// [`TEXT_SIZES`] plus the names of the former steps (`default`, `larger`) that no new name
/// shares, so a file written before the rename still loads.
const TEXT_SIZES_READ: [(TextSize, &str); 6] = [
    (TextSize::Tiny, "tiny"),
    (TextSize::Small, "small"),
    (TextSize::Medium, "medium"),
    (TextSize::Large, "large"),
    (TextSize::Small, "default"),
    (TextSize::Large, "larger"),
];

fn choice_field<T: Copy>(choice: &Map<String, Value>, at: &str, key: &str, names: &[(T, &str)]) -> Result<Option<T>, SelectionError> {
    match choice.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().and_then(|s| names.iter().find(|(_, n)| *n == s)).map(|(c, _)| Some(*c)).ok_or_else(|| {
            let list: Vec<&str> = names.iter().map(|(_, n)| *n).collect();
            corrupt(&format!("\"{at}.{key}\" is not {}", list.join(", ")))
        }),
    }
}

fn choice_name<T: PartialEq>(names: &[(T, &'static str)], value: &T) -> Value {
    names.iter().find(|(c, _)| c == value).map_or(Value::Null, |(_, n)| Value::from(*n))
}

fn corrupt(why: &str) -> SelectionError {
    SelectionError::Corrupt(why.to_owned())
}

/// `raw` (the object last read from disk, or empty) with the known fields set to `next`, as version 2. Fields nobody
/// chose are left out; with none chosen, `suite` stays as it was. An app entry left with no key is removed; keys this
/// build doesn't know stay, in `suite` and in each app entry.
pub(crate) fn render_selection(raw: &mut Map<String, Value>, next: &Accepted, written_by: &str) -> Vec<u8> {
    raw.insert("schema_version".into(), SELECTION_SCHEMA_VERSION.into());
    raw.insert("revision".into(), next.revision.into());
    raw.insert("library_revision".into(), next.library_revision.into());
    if !next.suite.is_empty() {
        let mut suite = match raw.remove("suite") {
            Some(Value::Object(suite)) => suite,
            _ => Map::new(),
        };
        write_choice(&mut suite, &next.suite);
        raw.insert("suite".into(), Value::Object(suite));
    }
    let mut entries = match raw.remove("apps") {
        Some(Value::Object(entries)) => entries,
        _ => Map::new(),
    };
    let none = SuiteChoice::default();
    let keys: BTreeSet<String> = entries.keys().cloned().chain(next.apps.keys().map(|app| app.as_str().to_owned())).collect();
    for key in keys {
        let mut entry = match entries.remove(&key) {
            Some(Value::Object(entry)) => entry,
            _ => Map::new(),
        };
        let own = AppId::parse(&key).ok().and_then(|app| next.apps.get(&app)).unwrap_or(&none);
        write_choice(&mut entry, own);
        if !entry.is_empty() {
            entries.insert(key, Value::Object(entry));
        }
    }
    set_or_remove(raw, "apps", (!entries.is_empty()).then_some(Value::Object(entries)));
    raw.insert("shown".into(), next.shown.iter().map(|id| Value::from(id.as_str())).collect());
    set_or_remove(raw, "favorites", (!next.favorites.is_empty()).then(|| next.favorites.iter().map(|id| Value::from(id.as_str())).collect()));
    set_or_remove(raw, "adopted", (!next.adopted.is_empty()).then(|| next.adopted.iter().map(|app| Value::from(app.as_str())).collect()));
    raw.insert("written_by".into(), written_by.into());
    let mut out = serde_json::to_vec_pretty(&*raw).unwrap_or_default();
    out.push(b'\n');
    out
}

/// `object` (a `suite` or app entry as read) with the known fields set to `choice`'s.
fn write_choice(object: &mut Map<String, Value>, choice: &SuiteChoice) {
    let theme = (choice.theme_light.is_some() || choice.theme_dark.is_some()).then(|| {
        // A version 1 string becomes the object; unknown keys in an object stay.
        let mut pair = match object.remove("theme") {
            Some(Value::Object(pair)) => pair,
            _ => Map::new(),
        };
        set_or_remove(&mut pair, "light", choice.theme_light.as_ref().map(|t| t.as_str().into()));
        set_or_remove(&mut pair, "dark", choice.theme_dark.as_ref().map(|t| t.as_str().into()));
        Value::Object(pair)
    });
    set_or_remove(object, "theme", theme);
    set_or_remove(object, "mode", choice.mode.map(|c| choice_name(&MODES, &c)));
    set_or_remove(object, "contrast", choice.contrast.map(|c| choice_name(&CONTRASTS, &c)));
    set_or_remove(object, "motion", choice.motion.map(|c| choice_name(&MOTIONS, &c)));
    set_or_remove(object, "size", choice.size.map(|c| choice_name(&SIZES, &c)));
    set_or_remove(object, "text_size", choice.text_size.map(|c| choice_name(&TEXT_SIZES, &c)));
}

fn set_or_remove(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(v) => map.insert(key.into(), v),
        None => map.remove(key),
    };
}

impl fmt::Display for SelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SelectionError::Corrupt(why) => write!(f, "the suite theme selection file is damaged: {why}"),
            SelectionError::TooNew { schema_version } => write!(
                f,
                "the suite theme selection was saved by a newer Craft app (format {schema_version}); this app won't change it until it is updated"
            ),
            SelectionError::TooLarge { len } => {
                write!(f, "the suite theme selection file is {} KiB; at most {} KiB is read", len.div_ceil(1024), MAX_SELECTION_BYTES / 1024)
            }
        }
    }
}

impl std::error::Error for SelectionError {}

#[cfg(test)]
pub(crate) mod tests {
    use craft_ui::testing::trial;
    use serde_json::json;

    use super::*;

    fn id(s: &str) -> ThemeId {
        ThemeId::parse(s).unwrap()
    }

    fn choice(theme: Option<&str>, mode: Option<ModeChoice>) -> SuiteChoice {
        SuiteChoice { theme_light: theme.map(id), theme_dark: theme.map(id), mode, ..SuiteChoice::default() }
    }

    fn both(theme: &str) -> SelectionChange {
        SelectionChange::themes(ThemePair::same(id(theme)))
    }

    // A pick that fills only the other mode's slot switches a fixed mode to it; under Sync, or when the fixed mode's
    // slot is filled, the mode stays.
    #[trial]
    fn showing_switches_a_fixed_mode_only_to_show_the_pick() {
        let dark = SelectionChange::theme_dark(id("craft.nord"));
        assert_eq!(dark.clone().showing(ModeChoice::Light).mode, Some(ModeChoice::Dark));
        assert_eq!(dark.clone().showing(ModeChoice::System).mode, None);
        assert_eq!(dark.showing(ModeChoice::Dark).mode, None);
        assert_eq!(SelectionChange::theme_light(id("craft.pro")).showing(ModeChoice::Dark).mode, Some(ModeChoice::Light));
        assert_eq!(both("craft.pro").showing(ModeChoice::Light).mode, None);
    }

    #[trial]
    fn merge_table() {
        let base = choice(Some("craft.artcraft"), Some(ModeChoice::System));
        let dark_disk = choice(Some("craft.artcraft"), Some(ModeChoice::Dark));
        // Only mine changed / another app changed the other field.
        assert_eq!(merge(&base, &base, &both("craft.graphite")), Some(choice(Some("craft.graphite"), Some(ModeChoice::System))));
        assert_eq!(merge(&base, &dark_disk, &both("craft.graphite")), Some(choice(Some("craft.graphite"), Some(ModeChoice::Dark))));
        // Same field: equal value is fine; a different value written elsewhere conflicts.
        assert_eq!(merge(&base, &dark_disk, &SelectionChange::mode(ModeChoice::Dark)), Some(dark_disk.clone()));
        assert_eq!(merge(&base, &dark_disk, &SelectionChange::mode(ModeChoice::Light)), None);
        // "Apply mine" resends the change on the disk state as base.
        assert_eq!(
            merge(&dark_disk, &dark_disk, &SelectionChange::mode(ModeChoice::Light)),
            Some(choice(Some("craft.artcraft"), Some(ModeChoice::Light)))
        );
        // Nothing chosen: a change writes only its own field.
        let none = SuiteChoice::default();
        assert_eq!(merge(&none, &none, &both("craft.graphite")), Some(choice(Some("craft.graphite"), None)));
        // Two apps on a fresh install, one choosing the theme, the other the mode: no conflict.
        let theme_only = choice(Some("craft.graphite"), None);
        assert_eq!(
            merge(&none, &theme_only, &SelectionChange::mode(ModeChoice::Light)),
            Some(choice(Some("craft.graphite"), Some(ModeChoice::Light)))
        );
        // Another app chose the same field first: equal is fine, different conflicts.
        assert_eq!(merge(&none, &theme_only, &both("craft.graphite")), Some(theme_only.clone()));
        assert_eq!(merge(&none, &theme_only, &both("craft.artcraft")), None);
        // A file that lost a field: the change writes into it.
        assert_eq!(merge(&base, &none, &SelectionChange::mode(ModeChoice::Dark)), Some(choice(None, Some(ModeChoice::Dark))));
    }

    #[trial]
    fn version_1_is_read_into_both_slots_and_upgraded_on_write() {
        let v1 = br#"{"schema_version":1,"revision":6,"library_revision":1,"suite":{"theme":"user.navy","mode":"system","x":2}}"#;
        let doc = parse_selection(v1).unwrap();
        assert_eq!(doc.accepted.suite, choice(Some("user.navy"), Some(ModeChoice::System)));
        let next = Accepted {
            suite: SelectionChange::theme_dark(id("craft.pro")).applied_to(&doc.accepted.suite),
            revision: 7,
            library_revision: 1,
            ..doc.accepted.clone()
        };
        let mut raw = doc.raw;
        let out = render_selection(&mut raw, &next, "t");
        let back: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(back["schema_version"], 2);
        assert_eq!(back["suite"], json!({"theme": {"light": "user.navy", "dark": "craft.pro"}, "mode": "system", "x": 2}));
        assert_eq!(parse_selection(&out).unwrap().accepted, next);
        // Each version's own theme form only.
        assert!(matches!(parse_selection(br#"{"schema_version":1,"suite":{"theme":{"light":"user.navy"}}}"#), Err(SelectionError::Corrupt(_))));
        assert!(matches!(parse_selection(br#"{"schema_version":2,"suite":{"theme":"user.navy"}}"#), Err(SelectionError::Corrupt(_))));
    }

    /// A file written before "Show in apps" and per-app choices: the suite's library theme is shown, no app has its
    /// own choice, and the first write adds both keys while keeping what this build doesn't know.
    #[trial]
    fn a_file_without_apps_or_shown_reads_the_suites_theme_as_shown_and_keeps_unknown_keys() {
        let v2 =
            br#"{"schema_version":2,"revision":3,"library_revision":2,"suite":{"theme":{"light":"craft.pro","dark":"hot-dog-stand"}},"later":true}"#;
        let doc = parse_selection(v2).unwrap();
        assert_eq!(doc.accepted.shown, BTreeSet::from([id("hot-dog-stand")]), "the library theme in use stays shown; built-ins aren't listed");
        assert!(doc.accepted.apps.is_empty());
        let photocraft = AppId::parse("photocraft").unwrap();
        let change = SelectionChange::theme_dark(id("navy")).then(SelectionChange::mode(ModeChoice::Dark));
        let mut next = merge_scoped(&doc.accepted, &doc.accepted, &Scope::App(photocraft.clone()), &change).unwrap();
        next.revision = 4;
        let mut raw = doc.raw;
        let out = render_selection(&mut raw, &next, "t");
        let back: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(back["schema_version"], 2);
        assert_eq!(back["later"], true);
        assert_eq!(back["apps"], json!({"photocraft": {"theme": {"dark": "navy"}, "mode": "dark"}}));
        assert_eq!(back["shown"], json!(["hot-dog-stand", "navy"]), "a theme used in an app becomes shown");
        let read = parse_selection(&out).unwrap().accepted;
        assert_eq!(read, next);
        assert_eq!(read.choice(&Scope::App(photocraft)).theme_light, Some(id("craft.pro")), "unset fields follow the suite");
        // An empty list stays empty: it is the user's.
        assert!(parse_selection(br#"{"schema_version":2,"suite":{"theme":{"dark":"navy"}},"shown":[]}"#).unwrap().accepted.shown.is_empty());
    }

    #[trial]
    fn a_suite_change_clears_the_same_fields_from_every_app() {
        let (a, b) = (AppId::parse("photocraft").unwrap(), AppId::parse("wordcraft").unwrap());
        let mut disk = Accepted::default();
        disk.apps.insert(a.clone(), choice(Some("navy"), Some(ModeChoice::Dark)));
        disk.apps.insert(b.clone(), choice(Some("navy"), None));
        let next = merge_scoped(&disk, &disk, &Scope::Suite, &both("craft.graphite")).unwrap();
        assert_eq!(next.apps.get(&a), Some(&choice(None, Some(ModeChoice::Dark))), "fields the suite change leaves alone stay the app's");
        assert!(!next.apps.contains_key(&b), "an entry left empty is removed: the app follows the suite again");
        assert_eq!(next.choice(&Scope::App(b)).theme_dark, Some(id("craft.graphite")));
    }

    /// The first start with the suite keeps what the app showed, every field set, once; the mark survives a write.
    #[trial]
    fn adopt_pins_what_the_app_showed_once() {
        let app = AppId::parse("wordcraft").unwrap();
        let defaults = SuiteChoice::from(SuiteChoice::default().with_defaults(&craft_theme::AppDefaults {
            theme: ThemePair::same(id("craft.artcraft")),
            mode: ModeChoice::System,
            size: Size::Comfortable,
            sizes: Default::default(),
            set: Default::default(),
        }));
        let state = Accepted { suite: choice(Some("craft.graphite"), Some(ModeChoice::Light)), ..Accepted::default() };

        let own = adopt(&state, &app, &defaults, &ShownBefore::Own(SuiteChoice { mode: Some(ModeChoice::Dark), ..SuiteChoice::default() }));
        let pinned = SuiteChoice { mode: Some(ModeChoice::Dark), ..defaults.clone() };
        assert_eq!(own.apps.get(&app), Some(&pinned), "what it showed over its defaults, every field set");
        assert!(own.adopted.contains(&app));
        let later = SelectionChange::mode(ModeChoice::Light);
        let changed = merge_scoped(&own, &own, &Scope::App(app.clone()), &later).unwrap();
        assert_eq!(adopt(&changed, &app, &defaults, &ShownBefore::Own(SuiteChoice::default())), changed, "adopted once");

        let suite = adopt(&state, &app, &defaults, &ShownBefore::Suite);
        assert_eq!(suite.apps.get(&app), Some(&defaults.with_app(&state.suite)), "the suite's choice as it was");

        let mut held = state.clone();
        held.apps.insert(app.clone(), SuiteChoice { size: Some(Size::Compact), ..SuiteChoice::default() });
        let kept = adopt(&held, &app, &defaults, &ShownBefore::Suite);
        assert_eq!(kept.apps.get(&app).and_then(|own| own.size), Some(Size::Compact), "the app's own fields stay");

        let fresh = adopt(&Accepted::default(), &app, &defaults, &ShownBefore::Nothing);
        assert!(fresh.apps.is_empty() && fresh.adopted.contains(&app), "a fresh install only marks the app");
        let mut raw = Map::new();
        let bytes = render_selection(&mut raw, &fresh, "test");
        assert_eq!(parse_selection(&bytes).unwrap().accepted.adopted, fresh.adopted);
    }
}
