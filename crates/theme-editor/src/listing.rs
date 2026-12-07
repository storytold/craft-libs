//! The themes an editor host can show: the built-ins, then the library's, and the library's follow-up: opening a theme
//! for editing and following its file.

use crate::session::{SessionKey, Sessions, ThemeSession, ThemeSource};
use craft_theme::format;
use craft_theme::{ThemeDef, ThemeId, builtins};
use craft_theme_store::{FileStamp, Op, OpOutput, Snapshot, SuiteClient};
use craft_ui::contract::{Entry, PlainData, Tracked};
use craft_ui::runtime::env::RootEnv;
use std::sync::Arc;

/// Where a listed theme comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PlainData)]
#[non_exhaustive]
pub enum ThemeOrigin {
    /// Compiled into the build.
    Builtin,
    /// A file of the suite library, with its stamp when the list was made.
    Library(FileStamp),
}

/// One theme of the list.
#[derive(Clone, Debug, PlainData)]
#[non_exhaustive]
pub struct ListedTheme {
    /// The theme's id.
    pub id: ThemeId,
    /// Its display name.
    pub name: String,
    /// The saved definition.
    pub theme: Arc<ThemeDef>,
    /// Where it comes from.
    pub origin: ThemeOrigin,
}

/// Every theme the Theme select offers: the built-ins, then the library's in the library's order.
#[derive(Clone, Debug, PlainData)]
pub struct ThemeList {
    entries: Vec<ListedTheme>,
}

impl Default for ThemeList {
    /// The built-ins alone: the list before the library is listed.
    fn default() -> Self {
        ThemeList { entries: builtins().iter().map(|theme| builtin(&Arc::new(theme.clone()))).collect() }
    }
}

fn builtin(theme: &Arc<ThemeDef>) -> ListedTheme {
    ListedTheme { id: theme.id.clone(), name: theme.name.clone(), theme: Arc::clone(theme), origin: ThemeOrigin::Builtin }
}

impl ThemeList {
    /// The built-ins of `previous` and the library of `snapshot`. A theme whose id and stamp `previous` already lists
    /// keeps its definition, so an unchanged theme keeps its `Arc`.
    pub fn of(snapshot: &Snapshot, previous: &ThemeList) -> ThemeList {
        let library = snapshot.index.iter().map(|entry| {
            let origin = ThemeOrigin::Library(entry.stamp);
            let kept = previous.get(&entry.id).filter(|listed| listed.origin == origin);
            ListedTheme {
                id: entry.id.clone(),
                name: entry.name.clone(),
                theme: kept.map_or_else(|| Arc::new(entry.theme.clone()), |listed| Arc::clone(&listed.theme)),
                origin,
            }
        });
        let kept = previous.entries.iter().filter(|listed| listed.origin == ThemeOrigin::Builtin).cloned();
        ThemeList { entries: kept.chain(library).collect() }
    }

    /// Whether `other` lists the same themes with the same definitions.
    pub fn same_as(&self, other: &ThemeList) -> bool {
        self.entries.len() == other.entries.len()
            && self
                .entries
                .iter()
                .zip(&other.entries)
                .all(|(a, b)| a.id == b.id && a.name == b.name && a.origin == b.origin && Arc::ptr_eq(&a.theme, &b.theme))
    }

    /// The listed themes, built-ins first.
    pub fn iter(&self) -> impl Iterator<Item = &ListedTheme> {
        self.entries.iter()
    }

    /// The listed theme `id` names.
    pub fn get(&self, id: &ThemeId) -> Option<&ListedTheme> {
        self.entries.iter().find(|listed| listed.id == *id)
    }

    /// The theme `theme` was copied from (its `based_on`), as the list holds it now: a built-in or a library theme. The
    /// listed version may be newer than the one copied. `None` for a theme with no base, a base the list lacks, or a
    /// base that is the theme itself.
    pub fn base(&self, theme: &ThemeDef) -> Option<&ListedTheme> {
        let base = theme.based_on.as_ref().filter(|base| base.id != theme.id)?;
        self.get(&base.id)
    }

    /// The listed theme `id` names; the suite default when the list has none.
    pub fn get_or_default(&self, id: &ThemeId) -> &ListedTheme {
        self.get(id).or_else(|| self.get(&ThemeId::suite_default())).unwrap_or(&self.entries[0])
    }

    /// The entries of the Theme select: the built-ins, then the library's and the theme files open in `sessions`, each
    /// under a heading of their own.
    pub fn select_entries(&self, sessions: &Sessions) -> Vec<Entry<SessionKey>> {
        let mut entries = Vec::with_capacity(self.entries.len() + 1);
        let mut library = false;
        for listed in &self.entries {
            if !library && matches!(listed.origin, ThemeOrigin::Library(_)) {
                library = true;
                entries.push(Entry::heading("Library"));
            }
            let key = SessionKey::Theme(listed.id.clone());
            let name = edited_name(sessions.get(&key), &listed.name);
            entries.push(Entry::new(key, name));
        }
        let mut files = sessions.iter().filter_map(|session| Some((session.path()?, session))).peekable();
        if files.peek().is_some() {
            entries.push(Entry::heading("Files"));
        }
        for (path, session) in files {
            let file = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
            entries.push(Entry::new(session.key(), edited_name(Some(session), &format!("{} ({file})", session.draft().name))));
        }
        entries
    }
}

/// `name`, marked as edited when its open `session` holds changes not saved.
fn edited_name(session: Option<&ThemeSession>, name: &str) -> String {
    match session {
        Some(session) if session.is_dirty() => format!("{name} (edited)"),
        _ => name.to_owned(),
    }
}

/// The file of a library theme that was asked for, and the stamp the list showed for it.
struct Opening {
    request: u64,
    id: ThemeId,
    stamp: FileStamp,
}

/// The theme the host shows at its root.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum RootTheme {
    /// A built-in theme, by id.
    Builtin(ThemeId),
    /// The saved definition of a library theme or a theme file.
    Library(Arc<ThemeDef>),
}

impl RootTheme {
    /// The id of the theme.
    pub fn id(&self) -> &ThemeId {
        match self {
            RootTheme::Builtin(id) => id,
            RootTheme::Library(def) => &def.id,
        }
    }

    /// Makes this the theme `env` resolves from.
    pub fn apply(self, env: &mut RootEnv) {
        match self {
            RootTheme::Builtin(id) => env.set_theme(id),
            RootTheme::Library(def) => env.set_library_theme(def),
        }
    }
}

/// What the host must act on after [`ThemeLibrary::sync`] or [`ThemeLibrary::open`].
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Synced {
    /// Whether the client took a new snapshot: what the host derives from it (the loaded icon packs) may have changed.
    pub synced: bool,
    /// The theme to show at the root, when it changed or must be shown again.
    pub show: Option<RootTheme>,
    /// Something to tell the user.
    pub note: Option<String>,
    /// Themes whose restored drafts were discarded because the theme is no longer in the library; the host removes
    /// their records.
    pub discarded: Vec<ThemeId>,
}

/// The host's state the library works on.
pub struct Held<'a> {
    list: &'a mut Tracked<ThemeList>,
    sessions: &'a mut Sessions,
    wanted: &'a mut Option<ThemeId>,
    shown: &'a SessionKey,
}

impl<'a> Held<'a> {
    /// The host's state: the themes the select offers, the open sessions, the saved library theme that waits for the
    /// library's first listing, and the document the root shows.
    pub fn new(list: &'a mut Tracked<ThemeList>, sessions: &'a mut Sessions, wanted: &'a mut Option<ThemeId>, shown: &'a SessionKey) -> Self {
        Held { list, sessions, wanted, shown }
    }
}

/// The follow-up of the suite library behind a theme select: the list of themes, opening one for editing, and
/// following its file. The host owns the [`SuiteClient`] and passes it to each step.
#[derive(Default)]
pub struct ThemeLibrary {
    opening: Option<Opening>,
    /// The library theme last returned to show, so an unchanged listing does not show it again.
    shown: Option<Arc<ThemeDef>>,
    /// Whether the restored drafts were checked against the listed library.
    drafts_checked: bool,
}

impl ThemeLibrary {
    /// A library with nothing pending.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes what the suite folder changed: rebuilds the list when the library's themes differ, finishes the open
    /// that waits for its file, resolves the wanted library theme once the library is listed, follows a newer file of
    /// the open theme and leaves a theme that is gone.
    pub fn sync(&mut self, suite: &mut SuiteClient, held: Held<'_>) -> Synced {
        let mut out = Synced::default();
        if !suite.sync() {
            return out;
        }
        out.synced = true;
        let Held { list, sessions, wanted, shown } = held;
        let snapshot = Arc::clone(suite.snapshot());
        let rebuilt = ThemeList::of(&snapshot, list);
        if !rebuilt.same_as(list) {
            **list = rebuilt;
        }
        out.note = self.finish_open(sessions, &snapshot);
        if snapshot.listed && !self.drafts_checked {
            self.drafts_checked = true;
            let gone: Vec<ThemeId> = sessions
                .iter()
                .filter(|s| matches!(s.source(), ThemeSource::Library { .. }) && list.get(s.id()).is_none())
                .map(|s| s.id().clone())
                .collect();
            for id in gone {
                sessions.remove(&id);
                let note = format!("Draft for {} discarded: the theme is no longer in the library", id.as_str());
                out.note = Some(match out.note.take() {
                    Some(earlier) => format!("{earlier}\n{note}"),
                    None => note,
                });
                out.discarded.push(id);
            }
        }
        if snapshot.listed
            && let Some(id) = wanted.take()
        {
            if list.get(&id).is_some() {
                out.show = self.open(suite, &id, list, sessions);
            } else {
                self.shown = None;
                out.show = Some(RootTheme::Builtin(ThemeId::suite_default()));
                out.note = Some(format!("The theme {} is not in the library; showing the default theme", id.as_str()));
            }
        }
        if snapshot.listed
            && wanted.is_none()
            && out.show.is_none()
            && let SessionKey::Theme(shown) = shown
            && !shown.is_builtin()
        {
            match list.get(shown) {
                None => {
                    self.shown = None;
                    out.show = Some(RootTheme::Builtin(ThemeId::suite_default()));
                    out.note = Some(format!("The theme {} was removed from the library; showing the default theme", shown.as_str()));
                }
                Some(listed) => {
                    if !self.shown.as_ref().is_some_and(|last| Arc::ptr_eq(last, &listed.theme)) {
                        self.shown = Some(Arc::clone(&listed.theme));
                        out.show = Some(RootTheme::Library(Arc::clone(&listed.theme)));
                    }
                    self.follow_file(suite, shown, list, sessions);
                }
            }
        }
        out
    }

    /// Opens theme `id`: a built-in at once, a library theme read-only until its file arrives. Returns the theme to
    /// show.
    pub fn open(&mut self, suite: &SuiteClient, id: &ThemeId, list: &ThemeList, sessions: &mut Sessions) -> Option<RootTheme> {
        let listed = list.get(id)?;
        let (def, origin) = (Arc::clone(&listed.theme), listed.origin);
        Some(match origin {
            ThemeOrigin::Builtin => {
                sessions.open(ThemeSession::builtin(def));
                self.opening = None;
                self.shown = None;
                RootTheme::Builtin(id.clone())
            }
            ThemeOrigin::Library(stamp) => {
                self.shown = Some(Arc::clone(&def));
                if let Some(session) = sessions.get(id).filter(|session| !session.is_read_only()) {
                    self.opening = None;
                    if !session.is_dirty() && session.stamp() != Some(stamp) {
                        self.request_file(suite, id, stamp);
                    }
                } else {
                    sessions.open(ThemeSession::read_only(Arc::clone(&def)));
                    self.request_file(suite, id, stamp);
                }
                RootTheme::Library(def)
            }
        })
    }

    fn request_file(&mut self, suite: &SuiteClient, id: &ThemeId, stamp: FileStamp) {
        let request = suite.watch().request(Op::Export(id.clone()));
        self.opening = Some(Opening { request, id: id.clone(), stamp });
    }

    /// Asks for the file of the open library theme again when its stamp is newer than the session's and the session
    /// has no edits.
    fn follow_file(&mut self, suite: &SuiteClient, id: &ThemeId, list: &ThemeList, sessions: &Sessions) {
        if self.opening.is_some() {
            return;
        }
        let Some(ThemeOrigin::Library(stamp)) = list.get(id).map(|listed| listed.origin) else { return };
        if sessions.get(id).is_some_and(|session| !session.is_read_only() && !session.is_dirty() && session.stamp() != Some(stamp)) {
            self.request_file(suite, id, stamp);
        }
    }

    fn finish_open(&mut self, sessions: &mut Sessions, snapshot: &Snapshot) -> Option<String> {
        let opening = self.opening.as_ref()?;
        let result = snapshot.result(opening.request)?;
        let Opening { id, stamp, .. } = self.opening.take()?;
        let parsed = match result {
            Ok(OpOutput::Exported(bytes)) => format::parse(bytes).map_err(|error| error.to_string()),
            Ok(_) => return None,
            Err(error) => Err(error.to_string()),
        };
        match parsed {
            Ok(file) => {
                match sessions.get_mut(&id) {
                    Some(session) if !session.is_read_only() => {
                        session.reload(file, stamp);
                    }
                    _ => {
                        sessions.open(ThemeSession::library(file, stamp));
                    }
                }
                None
            }
            Err(error) => Some(format!("The theme {} cannot be edited: {error}", id.as_str())),
        }
    }
}
