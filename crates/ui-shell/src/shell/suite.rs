//! `SuiteFollow`: an app shows the suite's appearance selection and its library themes.

use crate::runtime::env::RootEnv;
use crate::style::{AppIconSets, IconPacks};
use craft_theme::{AppChoice, AppDefaults, Mode, Selection, ThemeDef, ThemeId, theme_for};
use craft_theme_store::{SuiteClient, SuiteDir, SuiteWatch};
use egui::Context;
use std::sync::Arc;

/// The suite's selection as one app shows it: the suite's theme for each mode, mode, contrast, motion, size and text
/// size, with the app's own choice ([`AppChoice`]) over it and the app's [`AppDefaults`] for every field nobody chose,
/// and the library icon packs and app-icon sets those themes name.
///
/// Each frame the host calls [`sync`](Self::sync), then [`apply`](Self::apply) on the root the app built. `sync` is one
/// atomic load unless the suite folder changed; the watcher's thread asks for a repaint when it does, so nothing polls
/// per frame. `apply` writes the same values while nothing changed, so an idle frame resolves no tokens. The accent,
/// the app's sizes and its component set stay the app's own.
///
/// An app on `app::run` opts in by returning its follow from `ShellApp::suite_follow`, and the driver makes both
/// calls; an app with its own eframe `App` makes them in its `embed::before_input` closure. The app's Preferences page
/// works on [`client`](Self::client).
pub struct SuiteFollow {
    client: SuiteClient,
    defaults: AppDefaults,
    choice: Option<AppChoice>,
    /// The client was lent out: its shown choice may have changed without a new snapshot.
    lent: bool,
    shown: Followed,
    /// The library icon packs the shown themes name, as loaded in the client's snapshot.
    packs: Arc<IconPacks>,
    /// The library app-icon sets the shown themes name, as loaded in the client's snapshot.
    app_icon_sets: Arc<AppIconSets>,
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
    /// Follows the suite `client` shows, with the app's `defaults`.
    pub fn new(client: SuiteClient, defaults: AppDefaults) -> Self {
        let shown = followed(&client, &defaults, None, None);
        let packs = packs_of(&client, &Arc::default());
        let app_icon_sets = app_icon_sets_of(&client, &Arc::default());
        SuiteFollow { client, defaults, choice: None, lent: false, shown, packs, app_icon_sets }
    }

    /// Follows the suite folder ([`SuiteDir::resolve`]); the watcher asks `ctx` for a repaint when the folder changes.
    pub fn open(ctx: &Context, defaults: AppDefaults) -> Self {
        let ctx = ctx.clone();
        Self::new(SuiteClient::new(SuiteWatch::start(SuiteDir::resolve(false), move || ctx.request_repaint())), defaults)
    }

    /// Takes the suite's latest state. Returns whether what the app shows may have changed.
    pub fn sync(&mut self) -> bool {
        let changed = self.client.sync() | std::mem::take(&mut self.lent);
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
        env.mode = selection.mode;
        env.contrast = selection.contrast;
        env.motion = selection.motion;
        env.density = selection.size;
        env.text_size = selection.text_size;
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

    /// The app's own choice ("Use a different theme / mode / size in this app"), or `None` to follow the suite in
    /// every field. Its fields win over the suite's; its library themes load through the client, and the slot keeps
    /// what it shows until they have.
    pub fn set_app_choice(&mut self, choice: Option<AppChoice>) {
        self.client.set_app_theme(choice.as_ref().and_then(|choice| choice.theme.clone()));
        self.choice = choice;
        self.refollow();
    }

    /// What the app shows: its own choice over the suite's, its defaults for the rest.
    pub fn selection(&self) -> &Selection {
        &self.shown.selection
    }

    /// The client, for the app's Appearance page. A change made through it shows from the next `sync`.
    pub fn client(&mut self) -> &mut SuiteClient {
        self.lent = true;
        &mut self.client
    }

    fn refollow(&mut self) {
        self.shown = followed(&self.client, &self.defaults, self.choice.as_ref(), Some(&self.shown));
        self.packs = packs_of(&self.client, &self.packs);
        self.app_icon_sets = app_icon_sets_of(&self.client, &self.app_icon_sets);
    }
}

/// The library packs `client`'s snapshot loaded for the themes in use, as `held` holds them where unchanged.
fn packs_of(client: &SuiteClient, held: &Arc<IconPacks>) -> Arc<IconPacks> {
    IconPacks::follow(held, client.snapshot().active_packs.iter().map(|record| &*record.pack))
}

/// The library app-icon sets `client`'s snapshot loaded for the themes in use, as `held` holds them where unchanged.
fn app_icon_sets_of(client: &SuiteClient, held: &Arc<AppIconSets>) -> Arc<AppIconSets> {
    AppIconSets::follow(held, client.snapshot().active_app_icons.iter().map(|record| &*record.set))
}

/// What `client` shows for an app with `defaults` and `choice`. A theme equal to one `before` holds keeps its `Arc`.
fn followed(client: &SuiteClient, defaults: &AppDefaults, choice: Option<&AppChoice>, before: Option<&Followed>) -> Followed {
    let suite = client.shown().with_defaults(defaults);
    let selection = match choice {
        Some(choice) => choice.apply(&suite),
        None => suite,
    };
    let slot = |mode: Mode, held: &[Option<&RootTheme>]| {
        let wanted = selection.theme.slot(mode);
        // The app's own library theme not loaded yet: keep the look rather than fall back to the default meanwhile.
        if client.is_loading(wanted)
            && let Some(Some(kept)) = held.first()
        {
            return (*kept).clone();
        }
        let (def, _) = theme_for(&selection.theme, mode, defaults, &mut |id| client.theme(id));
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
