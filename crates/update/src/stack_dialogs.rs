//! The update dialogs on craft-ui's dialog host: [`UpdatePromptDialog`] (a release is available)
//! and [`UpdateCheckDialog`] (the result of a manual check), on [`Dialog`], with the app's name from the host
//! (`Host::app`) and its icon as `AppIcon` draws it (the theme's app-icon set, else `Host::app_icon`), the developer
//! and accent from the updater's [`App`], its icon when the host gives none, and the words from [`UpdateWords`].

use std::sync::{Arc, OnceLock};

use craft_theme::variant::{Emphasis, Tone, Variant};
use craft_theme::{AccentSeeds, Rgba};
use craft_ui::buttons::Link;
use craft_ui::contract::{Bind, Gap, Pad, PadEdges, Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::{Dialog, DialogId, DialogOutput, DialogResult, DialogStack, PromptLook, StackDialog, dialog_id};
use craft_ui::display::{AppIcon, AppIconSize, Badge, Shade, Spinner, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbSize;
use craft_ui::notices::Notice;
use craft_ui::runtime::env::{Env, Label, ThemeScope};
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{AppIconArt, TypeRole};
use craft_ui::text::SelectableText;
use egui::{Context, Ui};

use crate::app::App;
use crate::distribution::Distribution;
use crate::release::{Release, safe_web_link};
use crate::self_update;
use crate::updater::Status;
use craft_host::AppIconSource;

#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(test)]
pub(crate) mod tests;

const PROMPT_KEY: &str = "updateDialog.prompt";
const CHECK_KEY: &str = "updateDialog.check";

craft_ui::words! {
    /// The update dialogs' words, English by default.
    #[non_exhaustive]
    pub struct UpdateWords {
        available_title: "updateDialog.availableTitle" = "Update available";
        /// The chip after the app's name in the head of the prompt and of the check dialog's available state.
        update_badge: "updateDialog.updateBadge" = "Update";
        /// The head's version line already names the running version, so the message names only the new one.
        available_message: template "updateDialog.availableWithFixes" = "{app} {version} is available with the latest features and bug fixes.";
        /// The prompt and check dialog's sentence when a package manager updates this copy ([`mod@crate::distribution`]).
        package_managed: template "updateDialog.packageManaged" = "{app} {version} is available. {app} was installed with {manager}, so it can't update itself.";
        update_and_restart: "updateDialog.updateAndRestart" = "Update and Restart";
        /// The prompt's and the check dialog's button once an update is ready and waits for the app to close.
        restart_to_update: "updateDialog.restartToUpdate" = "Restart to Update";
        /// The prompt's update button while the app holds unsaved work it can save first.
        save_and_update: "updateDialog.saveAndUpdate" = "Save and Update";
        /// The prompt's status line while the app saves its work before the update.
        saving: "updateDialog.saving" = "Saving your work…";
        download: "updateDialog.download" = "Download";
        later: "updateDialog.later" = "Later";
        whats_new: "updateDialog.whatsNew" = "What's New";
        releases_listed: "updateDialog.releasesListed" = "All releases are listed at";
        /// The head's second line while a release is offered: the running version, then the new one.
        version_line: template "updateDialog.versionLine" = "v{running} - {version}";
        /// The head's second line under [`UpdateHeadLook::Thumbnail`].
        version_line_to: template "updateDialog.versionLineTo" = "v{running} to {version}";
        by_developer: template "updateDialog.byDeveloper" = "by {developer}";
        installing: "updateDialog.installing" = "Installing…";
        check_title: "updateDialog.checkTitle" = "Check for Updates";
        checking: "updateDialog.checking" = "Checking for updates…";
        up_to_date: template "updateDialog.upToDate" = "{app} {running} is the newest version.";
        failed: "updateDialog.failed" = "The update check failed.";
        /// The check dialog's reason when GitHub's request limit was reached ([`crate::updater::Status::RateLimited`]).
        rate_limited: "updateDialog.rateLimited" = "GitHub's request limit was reached. Try again later.";
        check_again: "updateDialog.checkAgain" = "Check Again";
        check_now: "updateDialog.checkNow" = "Check Now";
        not_checked: "updateDialog.notChecked" = "Updates have not been checked yet.";
        cannot_auto_update: "updateDialog.cannotAutoUpdate" = "Cannot auto-update this installation type. Please download manually.";
        /// The check dialog's link to the release notes in its available state.
        release_notes: "updateDialog.releaseNotes" = "Release Notes";
        /// A ready update on Windows, which installs after the app exits ([`crate::updater::READY_TEXT`]).
        ready_after_exit: template "updateDialog.readyAfterExit" = "Update ready. Close {app} to install it.";
        /// A ready update on macOS and Linux, already in place ([`crate::updater::READY_TEXT`]).
        ready_installed: template "updateDialog.readyInstalled" = "The update is installed. Close {app} to finish; it restarts by itself.";
        managed: template "updateDialog.managed" = "{app} {running} follows the version chosen in the launcher, so it does not update itself.";
        /// A requested check while the app has turned update checks off ([`crate::updater::Status::Off`]).
        off: template "updateDialog.off" = "Update checks are turned off in {app}.";
        updated: template "updateDialog.updated" = "{app} updated to {version}.";
        install_failed: template "updateDialog.installFailed" = "The update could not be installed: {reason}";
    }
}

/// What the user chose in the update prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UpdateChoice {
    /// Update and Restart: the default where the app can update itself. Once the update is ready the
    /// button reads Restart to Update and asks the app to close.
    UpdateAndRestart,
    /// Open the release page in the browser (the default elsewhere).
    Download,
    /// Later: close the prompt for this run.
    Later,
}

/// The updater's app's icon, built for the life of the dialog from its `App::icon_png` the first time the host's app
/// has no icon; `None` inside when it has none or it fails its check.
type IconCell = OnceLock<Option<Arc<AppIconArt>>>;

/// How both update dialogs space their contents. Set this in the host's
/// `RootEnv::values` or a scope around its dialog host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum UpdateDialogSpacing {
    /// Use the dialog's own margins and the usual row gap.
    #[default]
    Standard,
    /// Add a regular inset to the body sides and the sides and bottom of the
    /// button row. Separate actions by a section gap. The title keeps its margin.
    Inset,
}

impl UpdateDialogSpacing {
    fn dialog(self, dialog: Dialog<'_>) -> Dialog<'_> {
        match self {
            Self::Standard => dialog,
            Self::Inset => dialog.button_row_spacing(Pad::Regular, Gap::Section),
        }
    }

    fn body(self) -> Stack<'static> {
        match self {
            Self::Standard => Stack::new(),
            Self::Inset => Stack::new().pad(Pad::Regular).pad_edges(PadEdges::Inline),
        }
    }
}

/// How the update dialogs set their head: the app's mark and the version line. An app sets it once at its root
/// (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum UpdateHeadLook {
    /// The mark an inline icon before the name; the version line reads "v1.2 - 1.3".
    #[default]
    Icon,
    /// The mark a medium thumbnail beside the name and version lines; the version line reads "v1.2 to 1.3". FilmCraft's.
    Thumbnail,
}

impl UpdateHeadLook {
    /// The version line's template under the look `env` gives.
    fn line<'w>(env: &Env, words: &'w UpdateWords) -> &'w craft_ui::runtime::env::WordTemplate {
        match env.get::<UpdateHeadLook>() {
            UpdateHeadLook::Icon => &words.version_line,
            UpdateHeadLook::Thumbnail => &words.version_line_to,
        }
    }
}

/// The app the dialogs are for: the installed host's name, and the updater's app (else the suite entry) for the icon
/// the host lacks, the developer and the accent, and for the id and name when there is no host.
struct Subject {
    id: &'static str,
    name: &'static str,
    icon_png: Option<&'static [u8]>,
    app: Option<&'static App>,
}

impl Subject {
    /// The host's app; `given` (the updater's, with the app's icon and accent) in place of the suite's entry.
    fn of(env: &Env, given: Option<&'static App>) -> Self {
        let host = env.view().host();
        let info = host.map(|host| host.app().clone());
        let app = given.or_else(|| info.as_ref().and_then(|info| App::by_id(info.id)));
        Self {
            id: info.as_ref().map_or_else(|| app.map_or("", |app| app.id), |info| info.id),
            name: info.as_ref().map_or_else(|| app.map_or("", |app| app.name), |info| info.name),
            icon_png: app.and_then(|app| app.icon_png),
            app,
        }
    }

    /// The app's brand accent over the theme, so the default button and the chip carry it; `None` keeps the theme's.
    fn theme(&self) -> Option<ThemeScope> {
        let [r, g, b] = self.app?.accent?;
        Some(ThemeScope::new().accent(AccentSeeds::same(Rgba::rgb(r, g, b))))
    }

    /// The icon, the name, the developer, the Update chip when `badge`, and `version_line`, as the head of both
    /// dialogs. The icon is the host's app's (`AppIcon::app`), else the updater's app's PNG; an app with neither shows
    /// `AppIcon`'s placeholder.
    fn head(&self, ui: &mut Ui, words: &UpdateWords, icon: &IconCell, version_line: &str, badge: bool) {
        let own = Env::of(ui).view().app_icon().is_some();
        let given = || icon.get_or_init(|| self.icon_png.and_then(|png| AppIconArt::of_source(&AppIconSource::new(png))).map(Arc::new)).clone();
        Row::new().show(ui, |ui, _| {
            // Under `UpdateHeadLook::Thumbnail` the app's mark is a medium thumbnail beside the name and version lines, as
            // the ArtCraft updater's head set it, not an inline icon of the first.
            let extent = match Env::of(ui).get::<UpdateHeadLook>() {
                UpdateHeadLook::Icon => AppIconSize::Icon,
                UpdateHeadLook::Thumbnail => AppIconSize::Thumb(ThumbSize::Medium),
            };
            if own {
                AppIcon::app("").extent(extent).show(ui);
            } else {
                AppIcon::of("", self.id, given()).extent(extent).show(ui);
            }
            // The name with its developer after it on one line, the versions under them in the monospace face, as the
            // ArtCraft updater set its head.
            Stack::new().show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Text::new(self.name).role(TypeRole::BodyStrong).show(ui);
                    if let Some(app) = self.app {
                        Text::new(words.by_developer.fill(&[("developer", app.developer)])).shade(Shade::Muted).show(ui);
                    }
                    if badge {
                        Badge::new(words.update_badge.clone()).variant(Variant::look(Emphasis::Solid, Tone::Accent)).show(ui);
                    }
                });
                Text::new(version_line.to_owned()).role(TypeRole::Mono).shade(Shade::Muted).show(ui);
            });
        });
    }
}

/// The spinner with the progress word, shown while an install runs.
fn busy(ui: &mut Ui, label: &Label) {
    Row::new().show(ui, |ui, _| {
        Spinner::new().show(ui);
        Text::new(label.clone()).show(ui);
    });
}

/// The body lines for a copy updated by a package manager: the translated sentence and the
/// package manager's own hint, selectable so a user can copy a command.
fn package_managed_body(ui: &mut Ui, words: &UpdateWords, app_name: &str, version: &str, distribution: &Distribution) {
    let message = words.package_managed.fill(&[("app", app_name), ("version", version), ("manager", &distribution.manager)]);
    Text::new(message).shade(Shade::Muted).show(ui);
    SelectableText::new(distribution.hint.clone(), &distribution.hint).multiline().show(ui);
}

/// "Update available", on the startup queue at [`StartupStage::Update`](craft_ui::dialog::StartupStage::Update)
/// so it never overlaps the GPU warning or recovery, or opened by a manual check that found a release. The user
/// sees the app's icon and name, the developer, the new and running versions, the release notes link, and Update
/// and Restart (Save and Update while the app holds work it can save first) / Download / Later in the platform
/// order; while an install or that save runs the install buttons are disabled and a status line shows. For a copy
/// updated by a package manager ([`mod@crate::distribution`]), the prompt shows the package manager's hint and offers
/// only Later. Enter takes the default (or closes as Later when managed), Esc is Later. Update and Restart keeps
/// the prompt open to show the install's progress ([`take_update_request`](UpdatePromptDialog::take_update_request)).
/// Later and Esc stay available while the install or the save runs. Result: [`UpdateChoice`].
#[derive(craft_ui::contract::Pattern)]
pub struct UpdatePromptDialog {
    id: DialogId,
    release: Release,
    running_version: String,
    self_updating: bool,
    status: Option<String>,
    installing: bool,
    /// The update is ready and waits for the app to close: the main button reads Restart to Update.
    ready: bool,
    /// The app holds unsaved work it can save: the main button reads Save and Update.
    offer_save: bool,
    /// The app is saving its work before the update.
    saving: bool,
    open: bool,
    /// Update and Restart was picked; the dialog stays open to show the install's progress.
    requested: bool,
    icon: IconCell,
    /// The app the updater offers the release for: its icon and accent.
    app: Option<&'static App>,
    /// A package manager updates this copy ([`mod@crate::distribution`]): the prompt shows its hint
    /// and offers neither Download nor an update, whatever `self_updating`, `ready` or `offer_save` say.
    distribution: Option<Distribution>,
}

impl UpdatePromptDialog {
    /// A prompt for `release`; `self_updating` offers Update and Restart as the default. Takes
    /// `distribution` from [`crate::distribution::distribution`].
    pub fn new(release: Release, running_version: impl Into<String>, self_updating: bool) -> Self {
        Self {
            id: dialog_id(PROMPT_KEY),
            release,
            running_version: running_version.into(),
            self_updating,
            status: None,
            installing: false,
            ready: false,
            offer_save: false,
            saving: false,
            open: true,
            requested: false,
            icon: IconCell::new(),
            app: None,
            distribution: crate::distribution::distribution(),
        }
    }

    /// Sets the package manager that updates this copy ([`mod@crate::distribution`]), replacing the
    /// value read from the environment in [`new`](UpdatePromptDialog::new). While set, the prompt
    /// shows the package manager's hint and offers only Later.
    pub fn set_distribution(&mut self, distribution: Option<Distribution>) {
        self.distribution = distribution;
    }

    /// Shows `app`'s icon, developer and accent; the updater passes the app it was made for. Without it the
    /// dialog shows the host's app as the suite lists it.
    pub fn set_app(&mut self, app: &'static App) {
        if self.app != Some(app) {
            self.app = Some(app);
            // The icon may come from the new app.
            self.icon = IconCell::new();
        }
    }

    /// Whether Update and Restart was picked since the last call. The dialog stays open on that pick, so the
    /// updater asks for it through `DialogHost::get_mut_by_id`.
    pub fn take_update_request(&mut self) -> bool {
        std::mem::take(&mut self.requested)
    }

    /// The install's progress line while [`installing`](UpdatePromptDialog::set_installing); the updater sets it
    /// through `DialogHost::get_mut_by_id`.
    pub fn set_status(&mut self, status: Option<String>) {
        self.status = status;
    }

    /// Disables the buttons while the installer runs.
    pub fn set_installing(&mut self, installing: bool) {
        self.installing = installing;
    }

    /// Shows the ready state: the main button reads Restart to Update and answers
    /// [`UpdateChoice::UpdateAndRestart`], which asks the app to close.
    pub fn set_ready(&mut self, ready: bool) {
        self.ready = ready;
    }

    /// Labels the main button Save and Update, for an app that holds unsaved work it can save before
    /// the update.
    pub fn set_offer_save(&mut self, offer_save: bool) {
        self.offer_save = offer_save;
    }

    /// Shows the save the app runs before the update: the status line says so and the install
    /// buttons are disabled, so the second click of a double click on Save and Update does nothing.
    pub fn set_saving(&mut self, saving: bool) {
        self.saving = saving;
    }

    /// Closes the prompt on the next pass with [`UpdateChoice::Later`], for a prompt the updater withdraws.
    pub fn withdraw(&mut self) {
        self.open = false;
    }

    /// The release the dialog offers.
    pub fn release(&self) -> &Release {
        &self.release
    }

    /// The footer buttons and their choices, in the order of the dialog's `picked`.
    fn footer_buttons(&self, words: &UpdateWords, enabled: bool) -> (Vec<FooterButton>, Vec<UpdateChoice>) {
        let mut choices = Vec::new();
        let mut buttons = Vec::new();
        if self.distribution.is_some() {
            // Nothing to download or install here: the package manager updates it.
        } else if self.self_updating || self.ready {
            let label = if self.offer_save {
                words.save_and_update.clone()
            } else if self.ready {
                words.restart_to_update.clone()
            } else {
                words.update_and_restart.clone()
            };
            choices.push(UpdateChoice::UpdateAndRestart);
            buttons.push(FooterButton::new(label, DialogRole::Accept).enabled(enabled).stays_open(true));
            choices.push(UpdateChoice::Download);
            buttons.push(FooterButton::new(words.download.clone(), DialogRole::Other).enabled(enabled));
        } else {
            choices.push(UpdateChoice::Download);
            buttons.push(FooterButton::new(words.download.clone(), DialogRole::Accept).enabled(enabled));
        }
        choices.push(UpdateChoice::Later);
        buttons.push(FooterButton::new(words.later.clone(), DialogRole::Cancel));
        (buttons, choices)
    }

    /// Shows one pass. The choices are the footer buttons' meanings, in the order of the dialog's `picked`.
    fn present(&mut self, ui: &mut Ui) -> (DialogOutput, Vec<UpdateChoice>) {
        let env = Env::of(ui);
        let words = env.words::<UpdateWords>();
        let subject = Subject::of(&env, self.app);
        let version = self.release.version_label();
        let message = words.available_message.fill(&[("app", subject.name), ("version", &version)]);
        let version_line = UpdateHeadLook::line(&env, &words).fill(&[("running", &self.running_version), ("version", &version)]);
        let enabled = self.distribution.is_some() || (!self.installing && !self.saving);
        let (buttons, choices) = self.footer_buttons(&words, enabled);
        // A blocked default button leaves the focus off the buttons: landing on another one would let Enter
        // answer with it.
        let initial = if enabled { Initial::Default } else { Initial::Keep };
        let (status, release, icon, distribution) = (&self.status, &self.release, &self.icon, self.distribution.as_ref());
        let busy_label = if self.saving {
            Some(words.saving.clone())
        } else if self.installing {
            Some(words.installing.clone())
        } else {
            None
        };
        let dialog = Dialog::prompt(words.available_title.clone());
        // An app whose prompts are message boxes keeps the release sentence to the message line.
        let dialog = if env.get::<PromptLook>() == PromptLook::Message { dialog.message_line() } else { dialog };
        let dialog = match subject.theme() {
            Some(scope) => dialog.theme(scope),
            None => dialog,
        };
        let spacing = env.get::<UpdateDialogSpacing>();
        let dialog = spacing.dialog(dialog);
        let shown = dialog.buttons(buttons).initial_focus(initial).close_on_enter(enabled).opened(Bind::bound(&mut self.open)).show(ui, |ui, _| {
            spacing.body().show(ui, |ui, _| {
                subject.head(ui, &words, icon, &version_line, true);
                if let Some(distribution) = distribution {
                    package_managed_body(ui, &words, subject.name, &version, distribution);
                } else {
                    if let Some(status) = status {
                        Notice::new(Tone::Warn, status.clone()).show(ui);
                    }
                    match &busy_label {
                        Some(label) => busy(ui, label),
                        None => {
                            Text::new(message.clone()).show(ui);
                        }
                    }
                }
                if safe_web_link(&release.html_url) {
                    Link::new(words.whats_new.clone()).url(release.html_url.clone()).show(ui);
                }
            });
        });
        (shown.output, choices)
    }
}

impl StackDialog for UpdatePromptDialog {
    type Result = UpdateChoice;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<UpdateChoice>> {
        let (output, choices) = self.present(ui);
        if output.closed.is_none() {
            self.requested |= output.picked.and_then(|at| choices.get(at)) == Some(&UpdateChoice::UpdateAndRestart);
            return None;
        }
        Some(DialogResult::Ok(output.picked.and_then(|at| choices.get(at).copied()).unwrap_or(UpdateChoice::Later)))
    }
}

/// What the user chose in the check-result dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CheckChoice {
    /// Close the dialog.
    Close,
    /// Not-checked state only: run the first check.
    CheckNow,
    /// Not-checked, up-to-date, managed and failed states and the available state: run another check.
    CheckAgain,
    /// Ready state only: the app calls `Updater::restart_to_update`, which asks it to close.
    RestartToUpdate,
    /// Available state only: install the release and restart (the default where the install can
    /// update itself); the app calls `Updater::request_install`, which works for any release the updater knows of.
    Update,
    /// Available state only: open the release page in the browser (the default where the install
    /// can't update itself).
    Download,
}

/// The result of a manual "Check for Updates": "not checked yet" with Check Now before the first
/// check, a spinner while checking, "newest version" when up to date, the launcher's choice when
/// it manages the version, and the error when it failed, each with OK and Check Again; an update
/// installing (OK), or ready and waiting for the app to close (OK and Restart to Update). It also
/// shows what the last update came to at the first start after it: a failure with Check Again,
/// or "updated to" as a modeless notice. The app opens it when the user starts a check, or when
/// `Updater::status` is not idle after the check at start, and feeds [`set_status`](UpdateCheckDialog::set_status) each pass; an available release
/// closes it and opens an [`UpdatePromptDialog`] instead, unless the app calls
/// [`set_available`](UpdateCheckDialog::set_available): the dialog then shows the "update
/// available" state itself, with Update and Restart (the default), a Release Notes link and Check Again
/// (while [`set_installing`](UpdateCheckDialog::set_installing) the install buttons are disabled
/// and the progress line shows). Where the install can't update itself the dialog says so from
/// the start and Download replaces Update and Restart. For a copy updated by a package manager
/// ([`mod@crate::distribution`]), the available state shows the package manager's hint and offers
/// OK and Check Again instead of Update and Restart or Download. Enter takes the default; Esc and
/// the close action close it. A host answers with [`set_choice`](UpdateCheckDialog::set_choice) and
/// `DialogHost::confirm_by_id`. Result: [`CheckChoice`].
#[derive(craft_ui::contract::Pattern)]
pub struct UpdateCheckDialog {
    id: DialogId,
    running_version: String,
    status: Status,
    available: Option<Release>,
    /// Whether this install can update itself, as the app set it.
    self_updating: Option<bool>,
    /// craft-update's detection of the same for the shown app, made on the first pass that needs it; used when the
    /// app set nothing.
    detected: Option<bool>,
    /// Whether the available release has a file this install can update from
    /// ([`self_update::release_installs`]), as of the last pass.
    release_installs: bool,
    /// The app id and release tag `release_installs` was read for: it reads the installed files, so a pass reads
    /// them again only when either changes.
    installs_read_for: Option<(&'static str, String)>,
    /// The release tag the updater's worker found and whether this copy can install it itself, once the worker has
    /// read that; the pass uses it instead of reading the host again.
    known_install: Option<(String, bool)>,
    installing: bool,
    message: Option<String>,
    /// What a programmatic answer gives; the state's default button's until set.
    chosen: Option<CheckChoice>,
    withdrawn: bool,
    open: bool,
    icon: IconCell,
    /// The words the app passed; the scope's [`UpdateWords`] when none.
    words: Option<Arc<UpdateWords>>,
    /// The updater's app: its icon and accent.
    app: Option<&'static App>,
    /// A package manager updates this copy ([`mod@crate::distribution`]): an available release shows
    /// its hint and offers OK and Check Again instead of Update and Restart or Download.
    distribution: Option<Distribution>,
}

impl UpdateCheckDialog {
    /// A dialog in the checking state for `running_version`. Takes `distribution` from
    /// [`crate::distribution::distribution`].
    pub fn new(running_version: impl Into<String>) -> Self {
        Self {
            id: dialog_id(CHECK_KEY),
            running_version: running_version.into(),
            status: Status::Checking,
            available: None,
            self_updating: None,
            detected: None,
            release_installs: true,
            installs_read_for: None,
            known_install: None,
            installing: false,
            message: None,
            chosen: None,
            withdrawn: false,
            open: true,
            icon: IconCell::new(),
            words: None,
            app: None,
            distribution: crate::distribution::distribution(),
        }
    }

    /// Sets the package manager that updates this copy ([`mod@crate::distribution`]), replacing the
    /// value read from the environment in [`new`](UpdateCheckDialog::new). While set, an available
    /// release shows the package manager's hint and offers OK and Check Again, with neither Update
    /// and Restart nor Download.
    pub fn set_distribution(&mut self, distribution: Option<Distribution>) {
        self.distribution = distribution;
    }

    /// Shows `app`'s icon, developer and accent; `Updater::run` passes its app each pass. Without it the dialog
    /// shows the host's app as the suite lists it.
    pub fn set_app(&mut self, app: &'static App) {
        if self.app != Some(app) {
            self.app = Some(app);
            // A pass drawn before the updater's first call decoded the host's icon and detected for the host's app.
            self.icon = IconCell::new();
            self.detected = None;
        }
    }

    /// Shows these words instead of the scope's [`UpdateWords`] (an app passes its translated words).
    #[must_use]
    pub fn words(mut self, words: UpdateWords) -> Self {
        self.words = Some(Arc::new(words));
        self
    }

    /// Sets whether the install can update itself, for an app that knows better than
    /// [`self_update::is_self_updating`] for the host's app (the dialog asks that when this isn't
    /// called). Without it Download replaces Update and Restart.
    #[must_use]
    pub fn with_self_updating(mut self, self_updating: bool) -> Self {
        self.self_updating = Some(self_updating);
        self
    }

    /// The updater's status this pass.
    pub fn set_status(&mut self, status: Status) {
        self.status = status;
    }

    /// Shows the "update available" state for `release`; `None` returns to the state of the
    /// [`status`](UpdateCheckDialog::set_status).
    pub fn set_available(&mut self, release: Option<Release>) {
        self.available = release;
    }

    /// The updater's worker found release `tag` and read whether this copy can install it itself; `None` while it has no
    /// answer. The dialog then does not read the host's CPU or the installed files on a pass.
    pub(crate) fn set_known_install(&mut self, known: Option<(&str, bool)>) {
        if self.known_install.as_ref().map(|(tag, installs)| (tag.as_str(), *installs)) != known {
            self.known_install = known.map(|(tag, installs)| (tag.to_owned(), installs));
            self.installs_read_for = None;
        }
    }

    /// Yields to the updater's release prompt unless this dialog presents an explicit release.
    pub(crate) fn withdraw_for_offer(&mut self) {
        self.withdrawn = true;
    }

    /// Disables the install buttons while the installer runs (`Updater::is_installing`).
    pub fn set_installing(&mut self, installing: bool) {
        self.installing = installing;
    }

    /// The install's progress or error line in the available state (`Updater::status_message`).
    pub fn set_message(&mut self, message: Option<String>) {
        self.message = message;
    }

    /// The answer a host-side `DialogHost::confirm_by_id` gives, as pressing that button would;
    /// the state's default button until set. A choice the state doesn't offer, and an install
    /// choice while installing, give no answer.
    pub fn set_choice(&mut self, choice: CheckChoice) {
        self.chosen = Some(choice);
    }

    /// The release the available state shows. While checks are off ([`Status::Off`]) the dialog
    /// shows that message with OK instead, even when the updater still holds a release.
    fn shown_release(&self) -> Option<&Release> {
        self.available.as_ref().filter(|_| self.status != Status::Off)
    }

    /// The release page the available state links to, when it is a safe web link.
    fn notes_url(&self) -> Option<&str> {
        self.shown_release().map(|release| release.html_url.as_str()).filter(|url| safe_web_link(url))
    }

    /// The choices the current state offers with their roles, the default first.
    fn offered(&self, self_updating: bool) -> Vec<(CheckChoice, DialogRole)> {
        if self.shown_release().is_some() {
            if self.distribution.is_some() {
                return vec![(CheckChoice::Close, DialogRole::Accept), (CheckChoice::CheckAgain, DialogRole::Other)];
            }
            let install = if self_updating { CheckChoice::Update } else { CheckChoice::Download };
            return vec![(install, DialogRole::Accept), (CheckChoice::CheckAgain, DialogRole::Other)];
        }
        match self.status {
            Status::Idle => vec![(CheckChoice::CheckNow, DialogRole::Accept)],
            Status::Checking | Status::Installing | Status::Updated(_) | Status::Off => vec![(CheckChoice::Close, DialogRole::Accept)],
            Status::Ready => vec![(CheckChoice::Close, DialogRole::Accept), (CheckChoice::RestartToUpdate, DialogRole::Other)],
            Status::UpToDate | Status::Managed | Status::Failed(_) | Status::RateLimited | Status::InstallFailed(_) => {
                vec![(CheckChoice::Close, DialogRole::Accept), (CheckChoice::CheckAgain, DialogRole::Other)]
            }
        }
    }

    /// Whether `choice` can be answered now: the available state's buttons wait for a running install.
    fn answerable(&self, choice: CheckChoice) -> bool {
        !(self.installing
            && self.shown_release().is_some()
            && self.distribution.is_none()
            && matches!(choice, CheckChoice::Update | CheckChoice::Download | CheckChoice::CheckAgain))
    }

    /// A definitive answer for the displayed release. A copy updated by a package manager never
    /// installs updates itself; otherwise a host that opts in to self-update still needs the file
    /// check when the worker's combined install-and-file answer is negative.
    fn known_eligibility(&self) -> Option<bool> {
        if self.distribution.is_some() || self.self_updating == Some(false) {
            return Some(false);
        }
        let (tag, installs) = self.known_install.as_ref()?;
        if self.shown_release()?.tag != *tag || (!*installs && self.self_updating == Some(true)) {
            return None;
        }
        Some(*installs)
    }

    /// Whether this copy can install the shown release itself. Skips host and file reads while a
    /// package manager updates the copy, when the worker already answered, or when no release is
    /// shown.
    fn can_update(&mut self, app: Option<&'static App>) -> bool {
        if let Some(installs) = self.known_eligibility() {
            return installs;
        }
        // Without a release on show the choices do not depend on it, so the host is not read.
        if self.shown_release().is_none() {
            self.release_installs = true;
            self.installs_read_for = None;
            return false;
        }
        let self_updating = match self.self_updating {
            Some(given) => given,
            None => *self.detected.get_or_insert_with(|| app.is_some_and(self_update::is_self_updating)),
        };
        match (app, self.shown_release()) {
            (Some(app), Some(release)) => {
                let key = (app.id, release.tag.clone());
                if self.installs_read_for.as_ref() != Some(&key) {
                    self.release_installs = self_update::release_installs(app, release);
                    self.installs_read_for = Some(key);
                }
            }
            _ => {
                self.release_installs = true;
                self.installs_read_for = None;
            }
        }
        self_updating && self.release_installs
    }

    /// Shows one pass. The choices are the footer buttons' meanings, in the order of the dialog's `picked`.
    fn present(&mut self, ui: &mut Ui) -> (DialogOutput, Vec<CheckChoice>) {
        let env = Env::of(ui);
        let words = self.words.clone().unwrap_or_else(|| env.words::<UpdateWords>());
        let ok = env.words::<CommonWords>().ok.clone();
        let subject = Subject::of(&env, self.app);
        let self_updating = self.can_update(subject.app);
        let offered = self.offered(self_updating);
        let choices: Vec<CheckChoice> = offered.iter().map(|(choice, _)| *choice).collect();
        let buttons: Vec<FooterButton> = offered
            .iter()
            .map(|(choice, role)| {
                let label: Label = match choice {
                    CheckChoice::Close => ok.clone(),
                    CheckChoice::CheckNow => words.check_now.clone(),
                    CheckChoice::CheckAgain => words.check_again.clone(),
                    CheckChoice::Update => words.update_and_restart.clone(),
                    CheckChoice::Download => words.download.clone(),
                    CheckChoice::RestartToUpdate => words.restart_to_update.clone(),
                };
                FooterButton::new(label, *role).enabled(self.answerable(*choice))
            })
            .collect();
        let enter = offered.first().is_some_and(|(choice, _)| self.answerable(*choice));
        let initial = if enter { Initial::Default } else { Initial::Keep };
        let notes = self.notes_url().map(str::to_owned);
        let version = self.shown_release().map(Release::version_label);
        let (status, running, message, installing, icon, distribution) =
            (&self.status, &self.running_version, &self.message, self.installing, &self.icon, self.distribution.as_ref());
        let installing_label = words.installing.clone();
        // What the last update came to is a notice that leaves the app usable behind it.
        let dialog = Dialog::prompt(words.check_title.clone());
        let dialog = match subject.theme() {
            Some(scope) => dialog.theme(scope),
            None => dialog,
        };
        let dialog = if matches!(status, Status::Updated(_)) { dialog.modeless() } else { dialog };
        let spacing = env.get::<UpdateDialogSpacing>();
        let dialog = spacing.dialog(dialog);
        let shown = dialog.buttons(buttons).initial_focus(initial).close_on_enter(enter).opened(Bind::bound(&mut self.open)).show(ui, |ui, _| {
            spacing.body().show(ui, |ui, _| {
                if let Some(version) = &version {
                    let version_line = UpdateHeadLook::line(&Env::of(ui), &words).fill(&[("running", running), ("version", version)]);
                    subject.head(ui, &words, icon, &version_line, true);
                    if let Some(distribution) = distribution {
                        package_managed_body(ui, &words, subject.name, version, distribution);
                    } else {
                        if !self_updating {
                            Notice::new(Tone::Warn, words.cannot_auto_update.clone()).show(ui);
                        }
                        if let Some(message) = message {
                            Notice::new(Tone::Warn, message.clone()).show(ui);
                        }
                        if installing {
                            busy(ui, &installing_label);
                        } else {
                            let text = words.available_message.fill(&[("app", subject.name), ("version", version)]);
                            Text::new(text).show(ui);
                        }
                    }
                    if let Some(url) = &notes {
                        Link::new(words.release_notes.clone()).url(url.clone()).show(ui);
                    }
                    return;
                }
                subject.head(ui, &words, icon, &format!("v{running}"), false);
                match status {
                    Status::Checking => busy(ui, &words.checking.clone()),
                    Status::UpToDate => {
                        Text::new(words.up_to_date.fill(&[("app", subject.name), ("running", running)])).show(ui);
                    }
                    Status::Failed(_) | Status::RateLimited => {
                        let notice = match status {
                            Status::Failed(error) => Notice::new(Tone::Bad, error.clone()),
                            _ => Notice::new(Tone::Bad, words.rate_limited.clone()),
                        };
                        notice.title(words.failed.clone()).show(ui);
                        if let Some(app) = subject.app {
                            let url = app.releases_url();
                            Row::new().wrap(true).show(ui, |ui, _| {
                                Text::new(words.releases_listed.clone()).shade(Shade::Muted).show(ui);
                                Link::new(url.clone()).url(url.clone()).show(ui);
                            });
                        }
                    }
                    Status::Idle => {
                        Text::new(words.not_checked.clone()).show(ui);
                    }
                    Status::Installing => busy(ui, &installing_label),
                    Status::Ready => {
                        let ready = if cfg!(windows) { &words.ready_after_exit } else { &words.ready_installed };
                        Text::new(ready.fill(&[("app", subject.name)])).show(ui);
                    }
                    Status::Managed => {
                        Text::new(words.managed.fill(&[("app", subject.name), ("running", running)])).shade(Shade::Muted).show(ui);
                    }
                    Status::Off => {
                        Text::new(words.off.fill(&[("app", subject.name)])).shade(Shade::Muted).show(ui);
                    }
                    Status::Updated(version) => {
                        Text::new(words.updated.fill(&[("app", subject.name), ("version", version)])).show(ui);
                    }
                    Status::InstallFailed(reason) => {
                        Notice::new(Tone::Bad, words.install_failed.fill(&[("reason", reason)])).show(ui);
                    }
                }
            });
        });
        (shown.output, choices)
    }
}

impl StackDialog for UpdateCheckDialog {
    type Result = CheckChoice;

    fn id(&self) -> DialogId {
        self.id
    }

    /// What the last update came to is a notice that leaves the app usable behind it.
    fn modeless(&self) -> bool {
        matches!(self.status, Status::Updated(_))
    }

    /// Answers as pressing the chosen button would. A dialog not yet drawn and not told by
    /// [`with_self_updating`](UpdateCheckDialog::with_self_updating) uses the worker’s answer if it has one.
    fn confirm(&mut self, _: &Context) -> Option<CheckChoice> {
        let installable = self.known_eligibility().unwrap_or(self.self_updating.or(self.detected).unwrap_or(false) && self.release_installs);
        let offered = self.offered(installable);
        let choice = self.chosen.unwrap_or(offered.first()?.0);
        (offered.iter().any(|(offered, _)| *offered == choice) && self.answerable(choice)).then_some(choice)
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<CheckChoice>> {
        // Cancellation precedes the body so Idle never flashes during the release handoff.

        if self.withdrawn && self.available.is_none() {
            return Some(DialogResult::Cancel);
        }
        let (output, choices) = self.present(ui);
        output.closed?;
        Some(DialogResult::Ok(output.picked.and_then(|at| choices.get(at).copied()).unwrap_or(CheckChoice::Close)))
    }
}
