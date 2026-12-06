//! The theme under inspection, what the user picked in the panels, and the explanation the panels share.

use crate::editing::Refusal;
use crate::icons::{IconRefusal, IconsAction};
use crate::session::{CompanionEdit, EditRefused, SessionEdit, SessionKey, Sessions, ThemeSession};
use craft_theme::icon_pack::{IconPackDef, PackEdit};
use craft_theme::{AppId, AppSizes, Appearance, ColorToken, Explained, ThemeDef, explain_sized};
use craft_ui::contract::{MemoProps, PlainData, Tracked};
use craft_ui::style::{AppIconArt, IconPack, IconPacks};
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

/// What the packs a draft draws from are derived from: the library packs the host loaded and the session's pack draft.
#[derive(Clone, Copy, MemoProps)]
struct DraftPacks<'a> {
    library: &'a Tracked<Arc<IconPacks>>,
    pack: &'a Tracked<Option<Arc<IconPackDef>>>,
}

/// The icon packs `session`'s draft draws from: the `library` packs with the session's pack draft in place of the
/// library's version of it, so a preview shows the draft while the root keeps the library's. The library `Arc` itself
/// without a pack draft. Built again only when the library packs or the pack draft change; one build is shared by
/// every caller in a frame.
pub fn draft_icon_packs(ctx: &Context, session: &ThemeSession, library: &Tracked<Arc<IconPacks>>) -> Arc<IconPacks> {
    packs_with_draft(ctx, session.pack(), library)
}

/// The `library` packs with the pack draft `pack` in place: [`draft_icon_packs`] for a caller that holds the session's
/// tracked values, with the same shared build.
pub(crate) fn packs_with_draft(ctx: &Context, pack: &Tracked<Option<Arc<IconPackDef>>>, library: &Tracked<Arc<IconPacks>>) -> Arc<IconPacks> {
    let key = DraftPacks { library, pack };
    let built = craft_ui::runtime::derived::derived(ctx, Id::NULL.with("craft-theme-editor.draft-packs"), &key, || match &**pack {
        Some(pack) if library.get(&pack.id).is_none_or(|held| held.key() != IconPack::key_of(pack)) => Some(library.with_pack(pack)),
        _ => None,
    });
    match &*built {
        Some(packs) => Arc::clone(packs),
        None => Arc::clone(&**library),
    }
}

/// A row the user picked in the browser, the Problems view or the detail: a colour token, or a size by its
/// path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum Pick {
    /// A colour token.
    Token(ColorToken),
    /// A size, by its path such as `size.control.md`.
    Size(String),
}

/// What the theme panels share: the sessions of the documents opened, the picked row, the row Problems asks the browser
/// to bring into view, and the app layer. Its fields are apart, so a host can lend a session's draft and the app layer
/// to a subject while a panel edits the pick.
#[derive(Default)]
#[non_exhaustive]
pub struct ThemeWorkspace {
    /// One session per document opened in this run.
    pub sessions: Sessions,
    /// The row picked in the browser, the Problems view or the detail.
    pub pick: Tracked<Option<Pick>>,
    /// A row the Problems view asked the browser to bring into view; the browser clears it once it has.
    pub reveal: Tracked<Option<Pick>>,
    /// The app's size overrides: the sizes the panels explain with.
    pub sizes: Tracked<AppSizes>,
    /// What the Library panel shows; the host refreshes it ([`LibraryHost::refresh`](crate::LibraryHost::refresh)).
    pub library: Tracked<crate::library::LibraryState>,
    /// What the Library panel asked for since the host last took it ([`LibraryHost::run`](crate::LibraryHost::run)).
    pub library_actions: Vec<crate::library::LibraryAction>,
    /// The library icon packs the host loaded, as the root draws from them; the host sets it when they change.
    pub icon_packs: Tracked<Arc<IconPacks>>,
    /// The icon picked in the Icons panel's grid.
    pub icon: Tracked<Option<String>>,
    /// Why the last pack edit or icon file was refused, until a pack edit is taken.
    pub icon_refusal: Tracked<Option<IconRefusal>>,
    /// What the Icons panel asked for since the host last took it ([`IconsHost::run`](crate::IconsHost::run)).
    pub icon_actions: Vec<IconsAction>,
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
}

impl ThemeWorkspace {
    /// A workspace with no session, an empty app layer and nothing picked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sends `edits`, in order, to the session of `document`. An edit the result of which is not a valid theme becomes
    /// the session's [`refused`](crate::ThemeSession::refused); a refused update keeps the gesture's last proposal. A
    /// later set, revert or commit of a proposal clears it. A read-only session takes none of them.
    pub fn apply(&mut self, document: impl Into<SessionKey>, edits: Vec<SessionEdit>) {
        let Some(session) = self.sessions.get_mut(document) else { return };
        for edit in edits {
            // A pack edit's refusal names the icon it is about (none for the stroke width); it shows in the Icons panel.
            let pack = match &edit {
                SessionEdit::Companion { edit: CompanionEdit::IconPack(PackEdit::SetIcon { name, .. } | PackEdit::RemoveIcon { name }), .. } => {
                    Some(Some(name.clone()))
                }
                SessionEdit::Companion { edit: CompanionEdit::IconPack(_), .. } => Some(None),
                _ => None,
            };
            let key = match &edit {
                SessionEdit::Update { edit, .. } | SessionEdit::Set { edit, .. } => Some(edit.key()),
                SessionEdit::Revert { change, .. } => Some(change.key.clone()),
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
            match (session.edit(edit), pack) {
                (Ok(()), pack) => {
                    if clears {
                        session.set_refused(None);
                    }
                    if pack.is_some() && self.icon_refusal.is_some() {
                        *self.icon_refusal = None;
                    }
                }
                (Err(EditRefused::Invalid(errors)), Some(icon)) => {
                    let reason = errors.0.first().map_or_else(|| errors.to_string(), craft_theme::format::FormatError::message);
                    *self.icon_refusal = Some(IconRefusal { icon, reason });
                }
                (Err(EditRefused::Invalid(errors)), None) => session.set_refused(key.map(|key| Refusal { key, errors })),
                (Err(_), _) => return,
            }
        }
    }
}
