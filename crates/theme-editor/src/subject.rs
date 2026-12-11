//! The theme under inspection, what the user picked in the panels, and the explanation the panels share.

use crate::app_icons::{AppIconRefusal, AppIconsAction};
use crate::editing::Refusal;
use crate::icons::{IconRefusal, IconsAction};
use crate::selection::{Selected, Selection};
use crate::session::{CompanionEdit, EditRefused, SessionEdit, SessionKey, Sessions, ThemeSession};
use craft_theme::app_icons::{AppIconSetDef, AppIconsEdit};
use craft_theme::edit::ModeLink;
use craft_theme::graph::DependencyGraph;
use craft_theme::icon_pack::{IconPackDef, PackEdit};
use craft_theme::{AppId, AppSizes, Appearance, Explained, Mode, ThemeDef, Variants, explain_sized};
use craft_ui::contract::{MemoProps, PlainData, ThemeScope, Tracked};
use craft_ui::runtime::derived::derived;
use craft_ui::runtime::env::RootEnv;
use craft_ui::style::{AppIconArt, AppIconSet, AppIconSets, IconPack, IconPacks};
use egui::{Context, Id};
use std::sync::Arc;

/// The theme and appearance the panels explain, the app whose pins apply, and the app's size overrides. Every field is
/// a tracked value or a plain one, so a view or a derived value keyed on a subject follows every change of it.
#[derive(Clone, Copy, MemoProps)]
pub struct ThemeSubject<'a> {
    /// The committed draft of the theme's session.
    pub(crate) theme: &'a Tracked<Arc<ThemeDef>>,
    #[memo_props(hash = "a plain value: mode, contrast, size, text size and motion")]
    pub(crate) appearance: Appearance,
    #[memo_props(hash = "an app id: a string")]
    pub(crate) app: Option<&'a AppId>,
    pub(crate) sizes: &'a Tracked<AppSizes>,
}

impl<'a> ThemeSubject<'a> {
    /// The subject `theme` shows in `appearance` with the size overrides `sizes`, and no app pins.
    pub fn new(theme: &'a Tracked<Arc<ThemeDef>>, appearance: Appearance, sizes: &'a Tracked<AppSizes>) -> Self {
        ThemeSubject { theme, appearance, app: None, sizes }
    }

    /// The pins of `app` apply.
    #[must_use]
    pub fn app(mut self, app: &'a AppId) -> Self {
        self.app = Some(app);
        self
    }

    /// The theme explained.
    pub fn theme(&self) -> &'a ThemeDef {
        self.theme
    }
}

/// The id the explanation is derived under: one for every panel, so they share one build.
fn explanation_id() -> Id {
    Id::NULL.with("craft-theme-editor.explained")
}

/// The explanation of `subject`: built once per subject and shared by every panel that asks for it in a frame.
pub fn explained(ctx: &Context, subject: &ThemeSubject<'_>) -> Arc<Explained> {
    craft_ui::runtime::derived::derived(ctx, explanation_id(), subject, || {
        explain_sized(subject.theme, subject.appearance, subject.app, subject.sizes)
    })
}

/// One mode of the shown theme explained, with the dependency graph of its roles.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ModeExplained {
    /// The mode.
    pub mode: Mode,
    /// The theme explained in that mode, in the shown contrast and scope.
    pub explained: Arc<Explained>,
    /// Which role reads which in that mode.
    pub graph: DependencyGraph,
}

/// Each of `views` as its mode and explanation: what [`craft_theme::report`] and [`craft_theme::code::source_edits`] read.
pub(crate) fn explained_modes(views: &[Arc<ModeExplained>]) -> Vec<(Mode, &Explained)> {
    views.iter().map(|view| (view.mode, &*view.explained)).collect()
}

/// The modes the theme has, each explained: the shown mode's explanation is the panels' shared one, the other mode's is
/// derived from the subject under one id and kept while it does not change, so every panel that asks shares it and a
/// theme with one mode builds none. The Inspector and the Roles panel read their columns here.
pub fn mode_views(ctx: &Context, subject: &ThemeSubject<'_>) -> Vec<Arc<ModeExplained>> {
    mode_views_of(ctx, subject, subject.app)
}

/// The modes of `subject` explained with the pins of `app` applied: the subject's own app gives [`mode_views`], `None`
/// the theme's values alone, which an app scope shows under the app's. Each app has its own derived values.
pub fn mode_views_of(ctx: &Context, subject: &ThemeSubject<'_>, app: Option<&AppId>) -> Vec<Arc<ModeExplained>> {
    let modes: &[Mode] = match subject.theme().variants {
        Variants::Both => &[Mode::Light, Mode::Dark],
        Variants::LightOnly => &[Mode::Light],
        Variants::DarkOnly => &[Mode::Dark],
    };
    let shown = subject.theme().variants.mode_for(subject.appearance.mode);
    modes
        .iter()
        .map(|&mode| {
            if mode == shown && app == subject.app {
                // The panels' shared explanation; the view runs only when its inputs change, so its graph needs no cache.
                let explained = explained(ctx, subject);
                return Arc::new(ModeExplained { mode, graph: DependencyGraph::from_explained(&explained), explained });
            }
            let id = Id::NULL.with("craft-theme-editor.explained-other-mode").with((app.map(AppId::as_str), mode == shown));
            derived(ctx, id, subject, || {
                let appearance = Appearance { mode, ..subject.appearance };
                let explained = Arc::new(explain_sized(subject.theme, appearance, app, subject.sizes));
                ModeExplained { mode, graph: DependencyGraph::from_explained(&explained), explained }
            })
        })
        .collect()
}

/// A library collection of companions a theme draws from, which a preview shows with the session's draft of one of them
/// in place of the library's version: the icon packs and the app-icon sets. One derived value, one scope option and one
/// root setter serve both.
pub trait DraftLibrary: PlainData + Send + Sync + Sized + 'static {
    /// What defines one member: the pack or set definition.
    type Def: PlainData + Send + Sync + 'static;
    /// The session's draft of the member its theme names.
    fn draft(session: &ThemeSession) -> &Tracked<Option<Arc<Self::Def>>>;
    /// Whether the library holds no member equal in content to `def`.
    fn lacks(&self, def: &Self::Def) -> bool;
    /// The collection with `def` in place of the library's member of its id.
    fn with(&self, def: &Self::Def) -> Arc<Self>;
    /// `scope` drawing from `library` in place of the root's.
    fn in_scope(scope: ThemeScope, library: Arc<Self>) -> ThemeScope;
    /// The collection the root holds.
    fn in_root(env: &RootEnv) -> &Arc<Self>;
    /// Puts `library` at the root; the root keeps its value when it holds that very one.
    fn put_in_root(env: &mut RootEnv, library: &Arc<Self>);
}

impl DraftLibrary for IconPacks {
    type Def = IconPackDef;
    fn draft(session: &ThemeSession) -> &Tracked<Option<Arc<IconPackDef>>> {
        session.pack()
    }
    fn lacks(&self, def: &IconPackDef) -> bool {
        self.get(&def.id).is_none_or(|held| held.key() != IconPack::key_of(def))
    }
    fn with(&self, def: &IconPackDef) -> Arc<Self> {
        self.with_pack(def)
    }
    fn in_scope(scope: ThemeScope, library: Arc<Self>) -> ThemeScope {
        scope.icon_packs(library)
    }
    fn in_root(env: &RootEnv) -> &Arc<Self> {
        env.loaded_icon_packs()
    }
    fn put_in_root(env: &mut RootEnv, library: &Arc<Self>) {
        env.set_icon_packs(library);
    }
}

impl DraftLibrary for AppIconSets {
    type Def = AppIconSetDef;
    fn draft(session: &ThemeSession) -> &Tracked<Option<Arc<AppIconSetDef>>> {
        session.app_icons()
    }
    fn lacks(&self, def: &AppIconSetDef) -> bool {
        self.get(&def.id).is_none_or(|held| held.key() != AppIconSet::key_of(def))
    }
    fn with(&self, def: &AppIconSetDef) -> Arc<Self> {
        self.with_set(def)
    }
    fn in_scope(scope: ThemeScope, library: Arc<Self>) -> ThemeScope {
        scope.app_icon_sets(library)
    }
    fn in_root(env: &RootEnv) -> &Arc<Self> {
        env.loaded_app_icon_sets()
    }
    fn put_in_root(env: &mut RootEnv, library: &Arc<Self>) {
        env.set_app_icon_sets(library);
    }
}

/// The collection `session`'s draft draws from: the `library`'s with the session's draft in place of the library's
/// version of it, so a preview shows the draft while the root keeps the library's. The library `Arc` itself without a
/// draft or while the library holds it. Built again only when the library or the draft change; one build is shared by
/// every caller in a frame.
pub fn draft_library<L: DraftLibrary>(ctx: &Context, session: &ThemeSession, library: &Tracked<Arc<L>>) -> Arc<L> {
    library_with_draft(ctx, L::draft(session), library)
}

/// [`draft_library`] for a caller that holds the session's tracked draft, with the same shared build.
pub(crate) fn library_with_draft<L: DraftLibrary>(ctx: &Context, draft: &Tracked<Option<Arc<L::Def>>>, library: &Tracked<Arc<L>>) -> Arc<L> {
    // The key: the library's and the session's draft.
    let key = (library, draft);
    let built = craft_ui::runtime::derived::derived(ctx, Id::NULL.with("craft-theme-editor.draft-library"), &key, || match &**draft {
        Some(def) if library.lacks(def) => Some(library.with(def)),
        _ => None,
    });
    match &*built {
        Some(library) => Arc::clone(library),
        None => Arc::clone(&**library),
    }
}

/// What the theme panels share: the sessions of the documents opened, the selection, the scope's app, the mode link
/// and the app layer. Its fields are apart, so a host can lend a session's draft and the app layer to a subject while a
/// panel edits the selection.
#[derive(Default)]
#[non_exhaustive]
pub struct ThemeWorkspace {
    /// One session per document opened in this run.
    pub sessions: Sessions,
    /// The selection every panel shows, with its back and forward history.
    pub selection: Tracked<Selected>,
    /// A selection the Problems view asked the browser to bring into view; the browser clears it once it has.
    pub reveal: Tracked<Option<Selection>>,
    /// Set by Edit › Find…: the Roles panel focuses its search field in its next pass and clears it.
    pub find: Tracked<bool>,
    /// The app the editor is scoped to: its values show and edits write them. `None` is all apps.
    pub app: Tracked<Option<AppId>>,
    /// Whether the Fix Contrast dialog is open.
    pub fix_contrast: Tracked<bool>,
    /// The theme the open document is based on, as the host's list holds it; the host sets it when it changes.
    pub base: Tracked<Option<Arc<ThemeDef>>>,
    /// What the Changes panel compares the draft with.
    pub changes_against: Tracked<crate::changes::Since>,
    /// Whether edits write every mode of the theme or the one they are made in.
    pub link: Tracked<ModeLink>,
    /// The app's size overrides: the sizes the panels explain with.
    pub sizes: Tracked<AppSizes>,
    /// What the Library panel shows; the host refreshes it ([`LibraryHost::refresh`](crate::LibraryHost::refresh)).
    pub library: Tracked<crate::library::LibraryState>,
    /// Which level of the Library the panel shows.
    pub library_level: Tracked<crate::library::LibraryLevel>,
    /// What the Library panel asked for since the host last took it ([`LibraryHost::run`](crate::LibraryHost::run)).
    pub library_actions: Vec<crate::library::LibraryAction>,
    /// The library icon packs the host loaded, as the root draws from them; the host sets it when they change.
    pub icon_packs: Tracked<Arc<IconPacks>>,
    /// Why the last pack edit or icon file was refused, until a pack edit is taken.
    pub icon_refusal: Tracked<Option<IconRefusal>>,
    /// What the Icons panel asked for since the host last took it ([`IconsHost::run`](crate::IconsHost::run)).
    pub icon_actions: Vec<IconsAction>,
    /// The library app-icon sets the host loaded, as the root draws from them; the host sets it when they change.
    pub app_icon_sets: Tracked<Arc<AppIconSets>>,
    /// Why the last app-icon edit or file was refused, until an app-icon edit is taken.
    pub app_icon_refusal: Tracked<Option<AppIconRefusal>>,
    /// What the App icons panel asked for since the host last took it ([`AppIconsHost::run`](crate::AppIconsHost::run)).
    pub app_icon_actions: Vec<AppIconsAction>,
    /// The suite's apps, which the App icons panel lists; the host supplies them (from the launcher's catalog). Empty
    /// when it has none, and the panel lists the apps the set draft has entries for and the running app.
    pub apps: Tracked<Vec<SuiteApp>>,
}

/// An app of the suite, as the App icons panel lists it: its id, its name and the icon it ships, which shows while a
/// theme's app-icon set has no entry for it.
#[derive(Clone, Debug, PartialEq, PlainData)]
#[non_exhaustive]
pub struct SuiteApp {
    /// The app's id, as app-icon sets key their entries.
    pub id: AppId,
    /// The app's name.
    pub name: String,
    /// The icon the app ships; none when the host has none to give.
    pub shipped: Option<Arc<AppIconArt>>,
}

impl SuiteApp {
    /// The app `id`, named `name`, which ships `shipped`.
    pub fn new(id: AppId, name: impl Into<String>, shipped: Option<Arc<AppIconArt>>) -> Self {
        SuiteApp { id, name: name.into(), shipped }
    }

    /// Every app of the suite ([`craft_theme::suite_apps`]), shipping no icon.
    pub fn suite() -> Vec<SuiteApp> {
        craft_theme::suite_apps().into_iter().map(|(id, name)| SuiteApp::new(id, name, None)).collect()
    }
}

impl ThemeWorkspace {
    /// A workspace with no session, an empty app layer, nothing selected, all apps in scope and the modes linked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sends `edits`, in order, to the session of `document`. An edit the result of which is not a valid theme becomes
    /// the session's [`refused`](crate::ThemeSession::refused); a refused update keeps the gesture's last proposal. A
    /// later set, revert or commit of a proposal clears it. A read-only session takes none of them.
    pub fn apply(&mut self, document: impl Into<SessionKey>, edits: Vec<SessionEdit>) {
        let Some(session) = self.sessions.get_mut(document) else { return };
        for edit in edits {
            // A companion edit's refusal names what it is about (the icon, the app; none for the stroke width); it shows in
            // the Icons or App icons panel.
            let pack = match &edit {
                SessionEdit::Companion { edit: CompanionEdit::IconPack(PackEdit::SetIcon { name, .. } | PackEdit::RemoveIcon { name }), .. } => {
                    Some(Some(name.clone()))
                }
                SessionEdit::Companion { edit: CompanionEdit::IconPack(_), .. } => Some(None),
                _ => None,
            };
            let icons = match &edit {
                SessionEdit::Companion { edit: CompanionEdit::AppIcons(edit), .. } => Some(match edit {
                    AppIconsEdit::SetMaster { app, .. }
                    | AppIconsEdit::SetSmall { app, .. }
                    | AppIconsEdit::RemoveSmall { app, .. }
                    | AppIconsEdit::SetApp { app, .. }
                    | AppIconsEdit::RemoveApp { app } => Some(app.clone()),
                    _ => None,
                }),
                _ => None,
            };
            let keys = match &edit {
                SessionEdit::Update { edit, .. } | SessionEdit::Set { edit, .. } => Some(edit.keys()),
                SessionEdit::Revert { changes, .. } => Some(changes.iter().map(|change| change.key.clone()).collect()),
                _ => None,
            };
            let clears = match &edit {
                SessionEdit::Set { .. }
                | SessionEdit::Revert { .. }
                | SessionEdit::RevertAll { .. }
                | SessionEdit::Companion { .. }
                | SessionEdit::New { .. } => true,
                SessionEdit::Commit { .. } => session.live().is_some(),
                _ => false,
            };
            match session.edit(edit) {
                Ok(()) => {
                    if clears {
                        session.set_refused(None);
                    }
                    if pack.is_some() && self.icon_refusal.is_some() {
                        *self.icon_refusal = None;
                    }
                    if icons.is_some() && self.app_icon_refusal.is_some() {
                        *self.app_icon_refusal = None;
                    }
                }
                Err(EditRefused::Invalid(errors)) => {
                    let reason = errors.0.first().map_or_else(|| errors.to_string(), craft_theme::format::FormatError::message);
                    match (pack, icons) {
                        (Some(icon), _) => *self.icon_refusal = Some(IconRefusal { icon, reason }),
                        (None, Some(app)) => *self.app_icon_refusal = Some(AppIconRefusal { app, reason }),
                        (None, None) => session.set_refused(keys.map(|keys| Refusal { keys, errors })),
                    }
                }
                // A refusal without a reason to show (read-only, no companion) leaves the rest of the batch to be judged.
                Err(_) => {}
            }
        }
    }
}
