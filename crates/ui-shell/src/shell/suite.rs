//! `SuiteFollow`: an app shows the suite's appearance selection and its library themes.

use crate::runtime::env::RootEnv;
use crate::runtime::frame::{FrameInput, FrameOutput};
use crate::style::{AppIconSets, IconPacks};
use craft_theme::format::THEME_EXTENSION;
use craft_theme::{AppDefaults, AppId, Mode, Selection, ThemeDef, ThemeId, theme_for};
use craft_theme_store::{
    AppearanceAction, AppearanceDraft, Scope, SelectionChange, ShownBefore, ShownSets, SuiteClient, SuiteDir, SuiteView, SuiteWatch,
};
use egui::Context;
use std::sync::Arc;

mod steps;

/// What an app takes from the suite's selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Follows {
    /// The theme for each mode, mode, contrast, motion, size and text size: the app's whole appearance.
    #[default]
    Appearance,
    /// The theme, with the icon packs and app-icon sets it names. The root's mode, contrast, motion, size and text
    /// size stay the app's own, for an app whose own controls set them (ThemeCraft's components browser).
    Theme,
}

/// The suite's selection as one app shows it: the suite's theme for each mode, mode, contrast, motion, size and text
/// size, with the app's own choice from `selection.json` over it ([`Scope::App`]) and the app's [`AppDefaults`] for
/// every field nobody chose, and the library icon packs and app-icon sets those themes name.
///
/// Before each frame the host hands the follow the claimed theme drops of the frame's output
/// ([`take_dropped`](Self::take_dropped)), then calls [`frame`](Self::frame) on the input the app built: it syncs,
/// carries the import and removal steps on, applies the followed values to the root and claims `.crafttheme` drops for
/// the next frame. `sync` is one atomic load unless the suite folder changed; the watcher's thread asks for a repaint
/// when it does, so nothing polls per frame. `apply` writes the same values while nothing changed, so an idle frame
/// resolves no tokens. The accent, the app's sizes and its component set stay the app's own.
///
/// An app on `app::run` opts in by returning its follow from `ShellApp::suite_follow`, and the driver makes both
/// calls; an app with its own eframe `App` makes them in its `embed::before_input` closure. The app's Appearance menu
/// lists [`themes`](Self::themes) and writes a pick with [`choose`](Self::choose), so a pick in one app changes only
/// that app. Its Appearance group shows [`view`](Self::view) and edits an `AppearanceDraft`, which the host commits with
/// [`commit`](Self::commit) and, in a dialog host (Staged or LiveCancel), previews meanwhile with
/// [`preview`](Self::preview); the group's actions go to [`run`](Self::run).
///
/// Where an install lands: while a host has a preview set (its Appearance group is open; a Live host sets its empty
/// draft), every import, from the group, the menu or a `.crafttheme` drop on any window, lands in its draft: the host
/// takes it with [`take_imported`](Self::take_imported). Otherwise the "Theme installed" question asks where to use it.
/// A Staged Preferences window is in front while it is open, so the group is where the user looks.
pub struct SuiteFollow {
    client: SuiteClient,
    /// The app's own choice in `selection.json`.
    scope: Scope,
    app: AppId,
    defaults: AppDefaults,
    follows: Follows,
    shown: Followed,
    /// The library icon packs the shown themes name, as loaded in the client's snapshot.
    packs: Arc<IconPacks>,
    /// The library app-icon sets the shown themes name, as loaded in the client's snapshot.
    app_icon_sets: Arc<AppIconSets>,
    /// The draft the root shows over the selection, without writing it.
    preview: Option<AppearanceDraft>,
    steps: steps::Steps,
    /// The context of the last [`frame`](Self::frame), for the repaint a change made between frames asks for.
    ctx: Option<Context>,
}

/// What the follow puts at the root: the selection and the theme it shows in each mode.
struct Followed {
    selection: Selection,
    light: RootTheme,
    dark: RootTheme,
}

/// A theme as the root holds it.
#[derive(Clone)]
enum RootTheme {
    Builtin(ThemeId),
    /// The same `Arc` while the definition is unchanged, so the token cache finds it by pointer.
    Library(Arc<ThemeDef>),
}

impl SuiteFollow {
    /// Follows the suite `client` shows for the app `app` (its `AppInfo::id`), with the app's `defaults`.
    pub fn new(client: SuiteClient, app: AppId, defaults: AppDefaults) -> Self {
        let scope = Scope::App(app.clone());
        let shown = followed(&client, &app, &defaults, None, None);
        let packs = packs_of(&client, &Arc::default());
        let app_icon_sets = app_icon_sets_of(&client, &Arc::default());
        SuiteFollow {
            client,
            scope,
            app,
            defaults,
            follows: Follows::default(),
            shown,
            packs,
            app_icon_sets,
            preview: None,
            steps: steps::Steps::default(),
            ctx: None,
        }
    }

    /// Takes only what `follows` names from the selection.
    pub fn follows(mut self, follows: Follows) -> Self {
        self.follows = follows;
        self
    }

    /// Follows the suite folder ([`SuiteDir::resolve`]) for the app `app`; the watcher asks `ctx` for a repaint when
    /// the folder changes.
    pub fn open(ctx: &Context, app: AppId, defaults: AppDefaults) -> Self {
        let ctx = ctx.clone();
        Self::new(SuiteClient::new(SuiteWatch::start(SuiteDir::resolve(false), move || ctx.request_repaint())), app, defaults)
    }

    /// Adopts the suite on the app's first start with it: the app keeps the look it showed `before` as its own choice,
    /// every field set (its defaults where `before` leaves one unset), until the user changes it in this app or picks
    /// All Apps. Call it on every start, right after [`new`](Self::new) or [`open`](Self::open): the suite marks the
    /// app adopted in the same write, and once it has, the call sends nothing. A fresh install passes
    /// [`ShownBefore::Nothing`] and follows the suite. Shows from the next frame.
    pub fn adopt(&mut self, before: ShownBefore) {
        self.client.adopt(self.app.clone(), &self.defaults, before);
        self.refollow();
    }

    /// Whether the suite holds the app's adoption ([`adopt`](Self::adopt)): from then on the app may drop the
    /// preferences it kept its earlier look in.
    pub fn adopted(&self) -> bool {
        self.client.adopted(&self.app)
    }

    /// Takes the suite's latest state. Returns whether what the app shows may have changed: the suite folder changed,
    /// or the app changed the selection through [`client`](Self::client).
    pub fn sync(&mut self) -> bool {
        let changed = self.client.sync();
        if changed {
            self.refollow();
        }
        changed
    }

    /// Puts the followed values into `env`: the mode, contrast, motion, size, text size, the theme for the mode `env`
    /// resolves to on `ctx`, so a mode that follows the OS takes the other theme when the OS switches, and the library
    /// icon packs and app-icon sets the themes name, so the app's icon is the entry the shown theme's set has for it.
    pub fn apply(&self, ctx: &Context, env: &mut RootEnv) {
        let selection = &self.shown.selection;
        if self.follows == Follows::Appearance {
            env.mode = selection.mode;
            env.contrast = selection.contrast;
            env.motion = selection.motion;
            env.density = selection.size;
            env.text_size = selection.text_size;
        }
        let theme = match env.resolved(ctx).mode {
            Mode::Light => &self.shown.light,
            Mode::Dark => &self.shown.dark,
        };
        match theme {
            RootTheme::Builtin(id) => env.set_theme(id.clone()),
            RootTheme::Library(def) => env.set_library_theme(Arc::clone(def)),
        }
        env.set_icon_packs(&self.packs);
        env.set_app_icon_sets(&self.app_icon_sets);
    }

    /// Writes `change` to the app's own choice: an Appearance menu row (`craft::menu::ThemeChoice::change`). Only this
    /// app changes; its library themes load through the client, and each slot keeps
    /// what it shows until they have. It shows from the next `sync`.
    pub fn choose(&mut self, change: SelectionChange) {
        self.client.change(self.scope.clone(), change);
    }

    /// Applies the Appearance group's `draft`: this app's own choice is cleared first when it asks for "Same as All
    /// Apps", then its change is written to its target (All Apps also clears the fields it sets from every app's own
    /// choice). The preview ends: the root shows the selection, which holds the draft from now on.
    pub fn commit(&mut self, draft: AppearanceDraft) {
        self.client.commit(&self.app, draft);
        self.preview(None);
    }

    /// Shows `draft` over the selection, in this app only, writing nothing; `None` shows the selection again. A
    /// dialog host (Staged or LiveCancel) calls it while its Appearance group is open, and Cancel is `preview(None)`:
    /// nothing to restore. While a preview is set, an import lands in the draft ([`take_imported`](Self::take_imported))
    /// and a theme the draft picks counts as in use. The same draft again is no work.
    pub fn preview(&mut self, draft: Option<&AppearanceDraft>) {
        if self.preview.as_ref() == draft {
            return;
        }
        self.preview = draft.cloned();
        self.refollow();
        let sets = match &self.preview {
            Some(_) => {
                let themes = [&self.shown.light, &self.shown.dark].into_iter().filter_map(|theme| match theme {
                    RootTheme::Library(def) => Some(def),
                    RootTheme::Builtin(_) => None,
                });
                let themes: Vec<&Arc<ThemeDef>> = themes.collect();
                ShownSets::new(themes.iter().filter_map(|def| def.icon_pack.as_ref()), themes.iter().filter_map(|def| def.app_icons.as_ref()))
            }
            None => ShownSets::default(),
        };
        self.client.set_shown(sets);
        // The driver applied the root before the pass that previews; the next frame shows the draft.
        self.repaint();
    }

    /// Runs an action of the Appearance group or menu: Import opens the file picker for `.crafttheme` files and
    /// installs the picked themes, shown in the apps; Remove asks for confirmation and deletes the theme from the
    /// library, or says who uses it; Favorite marks the theme for every app. Import and Remove go on in the following
    /// frames ([`frame`](Self::frame)); their questions show on the main window.
    pub fn run(&mut self, action: AppearanceAction) {
        match action {
            AppearanceAction::Import => self.steps.import(),
            AppearanceAction::Remove(id) => self.steps.remove(id),
            AppearanceAction::Favorite(id, on) => {
                self.client.favorite(id, on);
            }
        }
        self.repaint();
    }

    /// The theme the last import installed while a preview was set, once: the host puts it in its draft
    /// (`SelectionChange::pick_theme`) and shows the page with the Appearance group.
    pub fn take_imported(&mut self) -> Option<ThemeId> {
        self.steps.imported.take()
    }

    /// True from an Import until its theme is installed or the picker was cancelled: the group disables its Import
    /// button meanwhile.
    pub fn importing(&self) -> bool {
        self.steps.importing()
    }

    /// Takes the `.crafttheme` files dropped on any window from `output` ([`FrameOutput::claimed_files`]) to install
    /// them: call it before the app reads `output`. The files are there because [`frame`](Self::frame) claimed them.
    pub fn take_dropped(&mut self, output: &mut FrameOutput) {
        let claimed = std::mem::take(&mut output.claimed_files);
        for (_, file) in claimed {
            if let Some(file) = steps::ThemeFile::dropped(file) {
                self.steps.dropped(file);
            }
        }
    }

    /// One frame's work on `input`, which the app built: takes the suite's latest state, carries the import and
    /// removal steps on (their dialogs on the main window, the picker through `input`'s host), applies the followed
    /// values to `input.root` ([`apply`](Self::apply)) and claims `.crafttheme` drops for the follow. Returns whether
    /// what the app shows may have changed.
    pub fn frame(&mut self, ctx: &Context, input: &mut FrameInput) -> bool {
        self.ctx = Some(ctx.clone());
        let mut changed = self.sync();
        if self.steps.busy() {
            let cx = steps::StepCx { client: &mut self.client, app: &self.app, draft: self.preview.as_ref(), host: input.host.as_deref() };
            if self.steps.run(ctx, cx) {
                changed |= self.sync();
            }
        }
        self.apply(ctx, &mut input.root);
        input.claim_files(&[THEME_EXTENSION]);
        changed
    }

    /// What the app shows: its own choice over the suite's, its defaults for the rest.
    pub fn selection(&self) -> &Selection {
        &self.shown.selection
    }

    /// The themes the app's Appearance menu and page list: the built-ins, then the library themes shown in the apps.
    pub fn themes(&self) -> Vec<ThemeDef> {
        self.client.snapshot().app_themes()
    }

    /// The suite's choice, the app's own and the library, for its Appearance group.
    pub fn view(&self) -> SuiteView {
        SuiteView { importing: self.importing(), ..self.client.app_view(&self.app) }
    }

    /// The client, to read: the snapshot, previews, loading state, notices (conflicts, failures, problems).
    pub fn client(&self) -> &SuiteClient {
        &self.client
    }

    /// The client, to write: store operations and answering its notices.
    pub fn client_mut(&mut self) -> &mut SuiteClient {
        &mut self.client
    }

    fn repaint(&self) {
        if let Some(ctx) = &self.ctx {
            crate::runtime::frame::request_repaint(ctx);
        }
    }

    fn refollow(&mut self) {
        self.shown = followed(&self.client, &self.app, &self.defaults, Some(&self.shown), self.preview.as_ref());
        self.packs = packs_of(&self.client, &self.packs);
        self.app_icon_sets = app_icon_sets_of(&self.client, &self.app_icon_sets);
    }
}

/// The library packs `client`'s snapshot loaded for the themes in use, as `held` holds them where unchanged.
fn packs_of(client: &SuiteClient, held: &Arc<IconPacks>) -> Arc<IconPacks> {
    IconPacks::follow(held, client.snapshot().active_packs.iter().map(|record| &record.pack))
}

/// The library app-icon sets `client`'s snapshot loaded for the themes in use, as `held` holds them where unchanged.
fn app_icon_sets_of(client: &SuiteClient, held: &Arc<AppIconSets>) -> Arc<AppIconSets> {
    AppIconSets::follow(held, client.snapshot().active_app_icons.iter().map(|record| &record.set))
}

/// What `client` shows for `app` with `defaults`, with `preview` over it: a previewed draft may pick any library
/// theme, loaded or not. A theme equal to one `before` holds keeps its `Arc`.
fn followed(client: &SuiteClient, app: &AppId, defaults: &AppDefaults, before: Option<&Followed>, preview: Option<&AppearanceDraft>) -> Followed {
    let choice = match preview {
        Some(draft) => client.shown_with(app, draft),
        None => client.shown(&Scope::App(app.clone())),
    };
    let selection = choice.with_defaults(defaults);
    let slot = |mode: Mode, held: &[Option<&RootTheme>]| {
        let wanted = selection.theme.slot(mode);
        // A picked library theme not loaded yet: keep the look rather than fall back to the default meanwhile.
        if client.is_loading(wanted)
            && let Some(Some(kept)) = held.first()
        {
            return (*kept).clone();
        }
        let (def, _) = match preview {
            Some(_) => theme_for(&selection.theme, mode, defaults, &mut |id| client.preview(id)),
            None => theme_for(&selection.theme, mode, defaults, &mut |id| client.theme(id)),
        };
        if def.id.is_builtin() {
            return RootTheme::Builtin(def.id);
        }
        let same = held.iter().flatten().find_map(|theme| match theme {
            RootTheme::Library(arc) if **arc == def => Some(Arc::clone(arc)),
            _ => None,
        });
        RootTheme::Library(same.unwrap_or_else(|| Arc::new(def)))
    };
    let light = slot(Mode::Light, &[before.map(|b| &b.light), before.map(|b| &b.dark)]);
    let dark = slot(Mode::Dark, &[before.map(|b| &b.dark), Some(&light), before.map(|b| &b.light)]);
    Followed { selection, light, dark }
}
