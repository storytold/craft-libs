//! The panel's model, what the host calls, and the view: the tabs and search across the top, the filters at the
//! reading start, the family cards, the details sheet and the download consent.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use crate::craft_font_catalog::{FontEnv, Limits, Os};
use crate::filter::{Query, Search};
use crate::index::{Category, Family, FontFile, Index, categories, source_label};
use crate::installed::{InstalledFamily, group, same_family_name};
use crate::store::{Conflict, Installer, MadeAvailable, RemoveRequest, StoreError};
use crate::{Catalog, FaceInfo, Source};
use craft_behavior::ColumnWidth;
use craft_host::{Host, Section, Wake};
use craft_i18n::Folder;
use craft_i18n::matcher::Matcher;
use craft_ui::contract::{Animate as _, Bind, NoValue, Outcome, Props as _, ShowContainer as _};
use craft_ui::dialog::Prompt;
use craft_ui::fonts::{EmbeddedFace, I18nScripts, UiFonts};
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::commands::{CommandSet as _, CommandState, Commands as _, FireSource};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::runtime::windows::WindowHost;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::{Context, Response, Ui};

use crate::axes::AxisValues;
use crate::panel::browse::{FontsBrowseWords, Texts};
use crate::panel::details::{DetailsSheet, DetailsWords, copies_left_in_place_text, system_font_issue_text};
use crate::panel::i18n::LANGUAGES;
use crate::panel::installs::{Clash, Installs, StoreKey};
use crate::panel::jobs::{self, Completed, Finished, Jobs, Kind, Request, Running, SystemFontChange};
use crate::panel::legal::LegalTexts;
use crate::panel::samples;
use crate::panel::subsets::Subsets;

/// Installs the standalone app's interface fonts in `ctx`: craft-ui's font stack for `language`, with `craft_faces`
/// (craft-fonts' faces the app embeds with craft-fonts-build, or none) and the system's fonts for every other
/// character. A host with its own fonts doesn't call it. The interface direction is the app's `RootEnv::direction`.
pub fn install_interface_fonts(ctx: &Context, language: &str, craft_faces: &[EmbeddedFace]) {
    UiFonts::new(&I18nScripts).languages(LANGUAGES).ui_language(language).craft_faces(craft_faces).install(ctx);
}

/// The filters column, whatever the list beside it shows; the list and toolbar take the rest.
const PANES: [ColumnWidth; 2] = [ColumnWidth::Fixed(248.0), ColumnWidth::fill(1.0)];
/// The panes of a panel less than [`WIDE_PANEL`] wide.
const NARROW_PANES: [ColumnWidth; 2] = [ColumnWidth::Fixed(212.0), ColumnWidth::fill(1.0)];
const WIDE_PANEL: f32 = 860.0;
/// A panel narrower than this, such as one in a dock, has no filters column: its Filters button shows the filters in
/// place of the list.
const COLUMN_PANEL: f32 = 560.0;

/// The most characters of the selected text the samples show.
const SELECTED_TEXT_CHARS: usize = 200;
const SELECTED_TEXT_SCAN_CHARS: usize = 4_096;

/// Preview downloads: at most this much per file, and this many faces in a session.
const PREVIEW_LIMITS: Limits = Limits { max_file_bytes: 64 << 20, max_faces_per_file: 512, max_added_faces: 20_000 };

craft_ui::words! {
    /// The words of the Fonts panel: the names it shows for categories, sources and styles, the download consent and
    /// the notes that belong to no card.
    pub struct FontsPanelWords {
        panel: "fontsPanel.panel" = "Fonts";
        sans_serif: "fontsPanel.sansSerif" = "Sans serif";
        serif: "fontsPanel.serif" = "Serif";
        display: "fontsPanel.display" = "Display";
        handwriting: "fontsPanel.handwriting" = "Handwriting";
        monospace: "fontsPanel.monospace" = "Monospace";
        font_store: "fontsPanel.fontStore" = "Font store";
        system: "fontsPanel.system" = "System";
        regular: "fontsPanel.regular" = "Regular";
        styles: count "fontsPanel.styles" = "{n} style" | "{n} styles";
        families: count "fontsPanel.families" = "{n} family" | "{n} families";
        setting_failed: template "fontsPanel.settingFailed" = "The download setting couldn't be saved: {error}";
        craft_apps_only_failed: template "fontsPanel.craftAppsOnlyFailed" = "The Craft apps only setting couldn't be applied: {error}";
        system_fonts_failed: template "fontsPanel.systemFontsFailed" = "Your system's fonts folder couldn't be updated: {error}";
        system_font_named_families_failed: template "fontsPanel.systemFontNamedFamiliesFailed" = "The fonts for {families} couldn't be updated in your system's fonts folder. Open a family to see why.";
        system_font_families_more: template "fontsPanel.systemFontFamiliesMore" = "{list} and {n} more";
        removal_failed: template "fontsPanel.removalFailed" = "{family} couldn't be removed: {error}";
        no_files_to_remove: "fontsPanel.noFilesToRemove" = "There are no font files to remove.";
        only_the_user: "fontsPanel.onlyTheUser" = "Only you can make this change, with your own click or key press. An automation client can't.";
        consent_title: template "fontsPanel.consentTitle" = "Download from {source}?";
        consent_text: template "fontsPanel.consentText" = "Craft Font Manager downloads {family} ({size}) from {source}, and checks every file before using it.";
        consent_text_host: template "fontsPanel.consentTextHost" = "Craft Font Manager downloads {family} ({size}) from {host}, the server of {source}, a source you added, and checks every file before using it.";
        consent_note: "fontsPanel.consentNote" = "Downloads stay allowed until you turn them off.";
        consent_allow: "fontsPanel.consentAllow" = "Download";
        download_canceled: "fontsPanel.downloadCanceled" = "Download canceled.";
        font_installed: template "fontsPanel.fontInstalled" = "{family} is installed.";
        replace_title: template "fontsPanel.replaceTitle" = "Replace {family}?";
        replace_text: template "fontsPanel.replaceText" = "{family} is already installed from {installed}. Replace it with the {source} version?";
        replace: "fontsPanel.replace" = "Replace";
        same_name_title: template "fontsPanel.sameNameTitle" = "{family} can't be installed";
        same_name_busy_text: template "fontsPanel.sameNameBusyText" = "{family} from {installed} is being installed. When that is done, you can replace it with the {source} version.";
        same_name_removing_text: template "fontsPanel.sameNameRemovingText" = "A font from {installed} is being removed. Try again when that finishes.";
        same_name_text: template "fontsPanel.sameNameText" = "A font installed outside the font store already has the name of {family} or of one of its styles, and the font store can't replace it. To install the {source} version, first remove that font with your system's font tools.";
    }
}

impl FontsPanelWords {
    /// The name of a category.
    pub(crate) fn category(&self, category: Category) -> &Label {
        match category {
            Category::SansSerif => &self.sans_serif,
            Category::Serif => &self.serif,
            Category::Display => &self.display,
            Category::Handwriting => &self.handwriting,
            Category::Monospace => &self.monospace,
        }
    }
}

/// What a sample shows when the user hasn't typed one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum Preset {
    /// A sentence in the language filtered by, or in the family's own script.
    #[default]
    Sentence,
    #[allow(missing_docs)]
    Alphabet,
    #[allow(missing_docs)]
    Numerals,
}

/// What the panel keeps between runs: the `fonts_panel` section of the app's settings, through the
/// [`Host`](craft_host::Host).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct FontsPanelSettings {
    /// The sample text; empty for the preset.
    pub sample: String,
    /// Which sample text shows while `sample` is empty.
    pub preset: Preset,
    /// Sample size in points, 12 to 120.
    pub size: f32,
    /// The user closed the note that downloads are off.
    pub hide_download_note: bool,
}

impl Section for FontsPanelSettings {
    const KEY: &'static str = "fonts_panel";
}

impl Default for FontsPanelSettings {
    fn default() -> Self {
        FontsPanelSettings { sample: String::new(), preset: Preset::Sentence, size: 36.0, hide_download_note: false }
    }
}

/// A tab of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Tab {
    /// Families installed on this machine.
    Installed,
    /// Families in the downloadable catalogue.
    Catalogue,
}

/// Which catalogue families show by install state: the panel's Show filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ShowFilter {
    /// Every family.
    #[default]
    All,
    /// Families installed here.
    Installed,
    /// Families not installed here.
    NotInstalled,
}

/// A font source of the catalogue and its families, whatever the filters: what a host lists beside the source.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourceCount {
    /// The source's ID, as [`FontsPanel::set_source`] takes it.
    pub id: String,
    /// Its display name (`Google Fonts`, `Noto`).
    pub name: String,
    /// Its families.
    pub families: usize,
    /// Its families installed here.
    pub installed: usize,
}

/// Which installed families show by where they come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Origin {
    #[default]
    All,
    System,
    Store,
}

/// What the Installed tab's list was worked out for: the search, the source and the catalog's generation.
type InstalledFilter = (String, Origin, Option<u64>);

/// What the app is built from; tests pass their own catalog, store and index.
#[non_exhaustive]
pub struct Options {
    /// The installed fonts the panel lists.
    pub catalog: Arc<Catalog>,
    /// Installs and removes fonts and fetches downloads.
    pub installer: Arc<dyn Installer>,
    /// The Google Fonts index, or why it couldn't be read.
    pub index: Result<Index, String>,
}

impl Options {
    /// Options over `catalog`, `installer` and `index`.
    pub fn new(catalog: Arc<Catalog>, installer: Arc<dyn Installer>, index: Result<Index, String>) -> Self {
        Options { catalog, installer, index }
    }
}

/// A download, waiting for the user's consent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pending {
    /// A family, and whether to copy it into the OS user font folder ([`Request::Install`]).
    Install(usize, Option<bool>),
    /// One file of a family, by its path in the index.
    InstallFile(usize, String),
    Preview(usize),
    /// An install, after removing other sources' families of the same name.
    Replace(Box<Pending>, Vec<RemoveRequest>),
}

impl Pending {
    pub(crate) fn family(&self) -> usize {
        self.download().family_here()
    }

    /// What it downloads: the install a replacement holds, else itself.
    fn download(&self) -> &Pending {
        match self {
            Pending::Replace(install, _) => install.download(),
            other => other,
        }
    }

    fn family_here(&self) -> usize {
        match self {
            Pending::Install(i, _) | Pending::InstallFile(i, _) | Pending::Preview(i) => *i,
            Pending::Replace(install, _) => install.family_here(),
        }
    }

    fn personal(&self) -> bool {
        matches!(self.download(), Pending::Install(_, Some(_)))
    }
}

/// An install that waits for the user, as fonts of the family's name are installed already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SameName {
    /// Other sources' store families have the name: Replace removes them and installs; Cancel installs nothing.
    Replace { install: Pending, others: Vec<StoreKey> },
    /// Fonts outside the store have it, which the store can't replace: nothing is installed.
    Outside(Pending),
    /// A conflicting family has a pending job. The string is its source ID.
    Busy(Pending, String, Kind),
}

/// The family the details sheet shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Detail {
    /// A family of the index, by position.
    Family(usize),
    /// An installed family, by name and source.
    Installed(String, Source),
}

/// The latest unresolved failure changing a family's OS font copies or sharing choice.
#[derive(Clone, Debug)]
pub(crate) enum SystemFontIssue {
    /// Fonts already there have its PostScript names, or sit where its copies would go.
    Refused(Vec<Conflict>),
    CopyFailed(String),
    WithdrawalFailed(String),
    ChoiceFailed(String),
}

/// A problem shown above the list.
#[derive(Clone, Debug)]
pub(crate) enum Problem {
    /// The download setting couldn't be saved.
    DownloadSetting(String),
    /// "Keep fonts in Craft apps only" couldn't be saved.
    CraftAppsOnly(String),
    /// The startup copy to the OS user font folder failed.
    SystemFonts(String),
    NoFilesToRemove,
    /// Injected input asked for a change only the user makes ([`FontsPanel::refuses_injected`]).
    OnlyTheUser,
}

impl FontsPanel {
    fn notice_label(&self, words: &FontsPanelWords) -> Option<Label> {
        let (template, error) = match self.notice.as_ref()? {
            Problem::OnlyTheUser => return Some(words.only_the_user.clone()),
            Problem::NoFilesToRemove => return Some(words.no_files_to_remove.clone()),
            Problem::DownloadSetting(error) => (&words.setting_failed, error),
            Problem::CraftAppsOnly(error) => (&words.craft_apps_only_failed, error),
            Problem::SystemFonts(error) => (&words.system_fonts_failed, error),
        };
        Some(Label::from(template.fill(&[("error", error.as_str())])))
    }

    pub(crate) fn notice_labels(&self, ui: &Ui, words: &FontsPanelWords, detail_key: Option<&str>) -> [Option<(&'static str, Label)>; 3] {
        let own = self.notice_label(words).map(|label| ("panel-problem", label));
        let without_files: Vec<_> = self
            .failed_removals
            .iter()
            // Catalogue cards also get their faces from these installed families.
            .filter(|failed| failed.hidden_by.is_none() && !self.installed.iter().any(|family| failed.job.removes_any(&family.faces)))
            .map(|failed| words.removal_failed.fill(&[("family", failed.job.family.as_str()), ("error", failed.failure.error.as_str())]))
            .collect();
        let removals = (!without_files.is_empty()).then(|| ("failed-removals", Label::from(without_files.join("\n"))));
        if self.system_font_issues.is_empty() && self.left_in_place.is_empty() {
            return [own, removals, None];
        }
        let env = Env::of(ui);
        let details = env.words::<DetailsWords>();
        let index = self.index();
        let families = self.system_font_issues.keys().chain(self.left_in_place.keys().filter(|key| !self.system_font_issues.contains_key(*key)));
        let mut openable = Vec::new();
        let mut lines = Vec::new();
        let mut leftovers = Vec::new();
        for key in families {
            let Some(issue) = self.system_font_issues.get(key) else {
                if detail_key != Some(key.as_str())
                    && let Some(files) = self.left_in_place.get(key)
                {
                    leftovers.extend_from_slice(files);
                }
                continue;
            };
            let (source, name) = key.split_once('\n').unwrap_or(("", key.as_str()));
            let name = index
                .as_ref()
                .and_then(|index| index.family_from(source, name))
                .map(|family| family.family.as_str())
                .or_else(|| {
                    self.installed.iter().filter(|family| family.source == Source::Store).find_map(|family| {
                        let files: Vec<_> = family.faces.iter().filter_map(|face| face.path.clone()).collect();
                        let installed_key = self
                            .installs
                            .owner_of_files(&files)
                            .map_or_else(|| family_key("", &family.name), |owner| family_key(&owner.source, &owner.family));
                        (!files.is_empty() && installed_key == *key).then_some(family.name.as_str())
                    })
                })
                .or((detail_key == Some(key.as_str())).then_some(name));
            if let Some(name) = name {
                openable.push((key.as_str(), name));
            } else {
                lines.push(system_font_issue_text(&details, issue));
                if let Some(files) = self.left_in_place.get(key) {
                    leftovers.extend_from_slice(files);
                }
            }
        }
        match openable.as_slice() {
            [(key, _)] if detail_key != Some(*key) => lines.extend(self.system_font_messages(&details, key).into_iter().flatten()),
            [_, _, ..] => {
                const NAMES_SHOWN: usize = 3;
                openable.sort_unstable_by_key(|&(key, name)| (name, key));
                let mut names = openable.iter().take(NAMES_SHOWN).map(|&(_, name)| name).collect::<Vec<_>>().join(", ");
                if openable.len() > NAMES_SHOWN {
                    let more = env.format().integer((openable.len() - NAMES_SHOWN) as u64);
                    names = words.system_font_families_more.fill(&[("list", &names), ("n", &more)]);
                }
                lines.insert(0, words.system_font_named_families_failed.fill(&[("families", &names)]));
            }
            _ => {}
        }
        if !leftovers.is_empty() {
            leftovers.sort();
            leftovers.dedup();
            lines.push(copies_left_in_place_text(&details, &leftovers));
        }
        let summary = (!lines.is_empty()).then(|| ("system-font-problem", Label::from(lines.join("\n"))));
        [own, removals, summary]
    }

    pub(crate) fn system_font_messages(&self, words: &DetailsWords, key: &str) -> [Option<String>; 2] {
        [
            self.system_font_issues.get(key).map(|issue| system_font_issue_text(words, issue)),
            self.left_in_place.get(key).map(|files| copies_left_in_place_text(words, files)),
        ]
    }
}

/// Why the last job for a family failed, and what Retry runs.
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub kind: Kind,
    pub error: String,
    pub retry: Option<Retry>,
}

struct FailedRemoval {
    job: Running,
    failure: Failure,
    /// The pending job that hides it.
    hidden_by: Option<u64>,
}

/// A failed download's target and action, independent of the index order.
#[derive(Clone, Debug)]
pub(crate) struct Retry {
    target: StoreKey,
    action: RetryAction,
}

#[derive(Clone, Debug)]
enum RetryAction {
    Install(Option<bool>),
    InstallFile(String),
    Preview,
}

pub(crate) struct Catalogue {
    pub index: Arc<Index>,
    pub search: Search,
}

/// The Fonts panel's state: the installed fonts and the catalogue with the search, the filters, the downloads in
/// progress and the settings. Build it with `Options`; the host shows it with [`FontsPanelView`] once per frame.
pub struct FontsPanel {
    pub(crate) settings: FontsPanelSettings,
    /// What the Host's section last held, so a change is written once.
    saved: Option<FontsPanelSettings>,
    /// The settings were read from the Host, on the first frame.
    settings_loaded: bool,
    pub(crate) tab: Tab,
    /// The panel shows its own download switch; off when the host has one in its settings.
    pub(crate) downloads_switch: bool,
    /// Installed fonts have an Apply button; off unless the host turns it on.
    pub(crate) offers_apply: bool,
    /// The running pass carries input an automation client injected.
    pub(crate) injected: bool,
    /// The face whose Apply was pressed in this pass, for the host.
    pub(crate) applied: Option<FaceInfo>,
    /// The text selected in the host's document, which the samples show in place of the user's own.
    pub(crate) selected_text: Option<String>,
    /// A narrow panel shows the filters in place of the list.
    pub(crate) filters_open: bool,
    pub(crate) catalog: Arc<Catalog>,
    pub(crate) installer: Arc<dyn Installer>,
    pub(crate) catalogue: Result<Catalogue, String>,
    /// Scopes controls whose positions belong to one index.
    pub(crate) index_generation: u64,
    pub(crate) query: Query,
    pending_language_id: Option<String>,
    pub(crate) show: ShowFilter,
    pub(crate) results: Vec<usize>,
    results_for: Option<(Query, ShowFilter, Option<String>, Option<u64>)>,
    /// Only this source's families (a source ID).
    pub(crate) source: Option<String>,
    /// The indexes being downloaded again (the sources' Update).
    sources_job: Option<std::sync::mpsc::Receiver<jobs::JobResult<Index>>>,
    /// What the Sources settings show: the URL being typed, and the last problem.
    pub(crate) source_url: String,
    pub(crate) source_message: Option<(bool, String)>,
    /// Families per category (all first) and per install state, for the other filters as set.
    pub(crate) category_counts: [usize; 6],
    pub(crate) show_counts: [usize; 3],
    pub(crate) installed: Vec<InstalledFamily>,
    /// The installed faces by the catalogue family they count toward.
    pub(crate) installs: Installs,
    installed_generation: Option<u64>,
    pub(crate) installed_text: String,
    pub(crate) origin: Origin,
    /// [`FontsPanel::installed_shown`] and what it was worked out for.
    installed_shown: (Vec<usize>, Option<InstalledFilter>),
    pub(crate) detail: Option<Detail>,
    /// The Cancel controls the details sheet last showed, each with its job.
    pub(crate) detail_cancels: Vec<(egui::Id, u64)>,
    /// Whether automation opened the sheet and triggered its automatic NOTICE read.
    pub(crate) detail_injected: bool,
    /// Downloaded preview files, never installed.
    pub(crate) previews: Arc<Catalog>,
    pub(crate) previewed: HashMap<String, Vec<FaceInfo>>,
    /// The previews from the font preview service.
    pub(crate) subsets: Subsets,
    /// The values the user set on the details sheet's axis sliders, by file sha256.
    pub(crate) detail_axes: HashMap<String, AxisValues>,
    /// Licence and NOTICE texts, by family, text and file.
    pub(crate) legal: LegalTexts,
    pub(crate) jobs: Jobs,
    /// A download waiting for consent, and whether automation requested it.
    pub(crate) asking: Option<(Pending, bool)>,
    /// An install waiting for the user's answer about fonts of its name already installed, and its input origin.
    pub(crate) same_name: Option<(SameName, bool)>,
    /// Install and preview problems, by source and index name.
    pub(crate) failed: HashMap<String, Failure>,
    /// Removal problems, matched to the files shown on either tab.
    failed_removals: Vec<FailedRemoval>,
    /// The last problem shown above the list.
    pub(crate) notice: Option<Problem>,
    /// Problems copying or withdrawing families, by store key.
    pub(crate) system_font_issues: HashMap<String, SystemFontIssue>,
    /// Changed copies left by withdrawals, by store key.
    pub(crate) left_in_place: HashMap<String, Vec<PathBuf>>,
    /// The worker's check for copies that have since been removed.
    left_in_place_check: Option<Receiver<HashMap<String, Vec<PathBuf>>>>,
    /// Whether the open sheet's shared family has files still to copy.
    /// Like download consent, it is read again after panel jobs other than previews and when the window regains focus.
    pub(crate) pending_copies: Option<(StoreKey, Vec<PathBuf>, bool)>,
    /// "Keep fonts in Craft apps only" as last read or set.
    pub(crate) craft_apps_only: bool,
    /// Whether the start-up copy of families whose choice is the OS user font folder was queued.
    shared_at_start: bool,
    /// The window had OS focus on the last pass.
    window_active: bool,
    /// The download consent as last read, for direct and injected input.
    consent: [Option<bool>; 2],
}

/// A family's key in the panel's state: families of the same name can come from two sources.
/// A removal goes by name alone (`source` empty).
pub(crate) fn family_key(source: &str, family: &str) -> String {
    format!("{source}\n{}", family.to_lowercase())
}

/// The host of an https URL.
fn url_host(url: &str) -> Option<&str> {
    url.strip_prefix("https://")?.split(['/', '?', '#']).next().filter(|h| !h.is_empty())
}

pub(crate) fn source_name(words: &FontsPanelWords, source: Source) -> &Label {
    match source {
        Source::Store => &words.font_store,
        _ => &words.system,
    }
}

/// The file of the face the list shows for a family of the index: the one closest to an upright regular.
pub(crate) fn list_file(family: &Family) -> Option<&FontFile> {
    family.files.iter().min_by_key(|f| (f.is_italic(), !f.has_weight(400, f.is_italic()), f.weight.abs_diff(400), !f.has_normal_width()))
}

/// The face closest to an upright regular.
pub(crate) fn regular(faces: &[FaceInfo]) -> Option<&FaceInfo> {
    faces.iter().min_by_key(|f| (f.italic, ((f.weight - 400.0).abs() * 10.0) as i64, ((f.width - 100.0).abs() * 10.0) as i64))
}

pub(crate) fn style_name<'a>(words: &'a FontsPanelWords, face: &'a FaceInfo) -> &'a str {
    if face.style.is_empty() { words.regular.as_str() } else { &face.style }
}

/// How many styles a family of the index has: each static file one, a variable file one per hundred of weight its
/// `wght` axis covers.
pub(crate) fn style_count(family: &Family) -> usize {
    family
        .files
        .iter()
        .map(|f| match f.axes.iter().find(|a| a.tag == "wght") {
            Some(a) => ((a.min / 100.0).ceil() as usize..=(a.max / 100.0).floor() as usize).count().max(1),
            None => 1,
        })
        .sum()
}

pub(crate) fn category_label(words: &FontsPanelWords, family: &Family) -> String {
    categories(family).map(|c| words.category(c).as_str()).collect::<Vec<_>>().join(", ")
}

impl FontsPanel {
    /// A panel whose settings are the Host's `fonts_panel` section, read on its first frame and written when the
    /// panel changes them; defaults kept in memory without a Host.
    pub fn new(options: Options) -> FontsPanel {
        let catalogue = options.index.map(|index| Catalogue { search: Search::new(&index), index: Arc::new(index) });
        let previews = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
        let subsets = Subsets::new(Arc::clone(&options.installer));
        FontsPanel {
            settings: FontsPanelSettings::default(),
            saved: None,
            settings_loaded: false,
            tab: Tab::Catalogue,
            downloads_switch: true,
            offers_apply: false,
            injected: false,
            applied: None,
            selected_text: None,
            filters_open: false,
            catalog: options.catalog,
            craft_apps_only: options.installer.craft_apps_only(),
            installer: options.installer,
            shared_at_start: false,
            catalogue,
            index_generation: 0,
            query: Query::default(),
            pending_language_id: None,
            show: ShowFilter::All,
            results: Vec::new(),
            results_for: None,
            source: None,
            sources_job: None,
            source_url: String::new(),
            source_message: None,
            category_counts: [0; 6],
            show_counts: [0; 3],
            installed: Vec::new(),
            installs: Installs::default(),
            installed_generation: None,
            installed_text: String::new(),
            origin: Origin::All,
            installed_shown: (Vec::new(), None),
            detail: None,
            detail_cancels: Vec::new(),
            detail_injected: false,
            previews,
            previewed: HashMap::new(),
            subsets,
            detail_axes: HashMap::new(),
            legal: LegalTexts::new(),
            jobs: Jobs::new(),
            asking: None,
            same_name: None,
            failed: HashMap::new(),
            failed_removals: Vec::new(),
            notice: None,
            system_font_issues: HashMap::new(),
            left_in_place: HashMap::new(),
            left_in_place_check: None,
            pending_copies: None,
            window_active: true,
            consent: [None; 2],
        }
    }

    /// Fetches the previews through `previews` instead of craft-font-store's client.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn with_previews(mut self, previews: craft_font_store::preview::Previews) -> FontsPanel {
        self.subsets.replace(previews);
        self
    }

    /// Reads the preview service and the previews setting again on the next pass, after a host's settings page changed
    /// them. The panel also reads them when it first shows and when its window regains focus.
    pub fn reload_preview_settings(&mut self) {
        self.subsets.read_settings_soon();
    }

    /// Whether previews from the font preview service are being fetched.
    pub fn loading_previews(&self) -> bool {
        self.subsets.loading()
    }

    /// Shows `index` (after the host fetched the sources, say). The details sheet closes, as family positions
    /// change.
    pub fn set_index(&mut self, index: Result<Index, String>) {
        if let Ok(old) = &self.catalogue {
            self.pending_language_id = self.query.language.and_then(|i| old.index.languages().get(i)).map(|language| language.id.clone());
        }
        self.query.language = index.as_ref().ok().and_then(|index| {
            let id = self.pending_language_id.take()?;
            index.languages().iter().position(|language| language.id == id)
        });
        self.catalogue = index.map(|index| Catalogue { search: Search::new(&index), index: Arc::new(index) });
        self.index_generation = self.index_generation.wrapping_add(1);
        self.results_for = None;
        self.detail = None;
        self.asking = None;
        self.same_name = None;
        if let Ok(c) = &self.catalogue
            && self.source.as_ref().is_some_and(|s| c.index.source(s).is_none())
        {
            self.source = None;
        }
    }

    /// Reads the indexes again without a request: after a source was added or removed.
    pub(crate) fn reload_index(&mut self) {
        let index = self.installer.indexes().map_err(|e| e.0);
        self.set_index(index);
    }

    /// Downloads every source's index again on a worker thread, when downloads are allowed.
    pub(crate) fn fetch_sources(&mut self, host: Option<&Arc<Host>>) {
        let injected = self.injected;
        if self.sources_job.is_some() || self.refuses_injected(false) {
            return;
        }
        if !jobs::download_installer(self.installer.as_ref(), injected).downloads_allowed() {
            if injected {
                self.notice = Some(Problem::OnlyTheUser);
            } else {
                self.consent[0] = Some(false);
            }
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let installer = Arc::clone(&self.installer);
        self.sources_job = Some(rx);
        let wake = self.jobs.waker();
        jobs::spawn(
            host,
            "font-sources",
            self.jobs.guarded(injected, false, move |refused| {
                let result = (!refused).then(|| jobs::download_installer(installer.as_ref(), injected).fetch_indexes());
                let _ = tx.send(result);
                wake.wake();
            }),
        );
    }

    /// Whether the sources' indexes are being downloaded again.
    pub fn fetching_sources(&self) -> bool {
        self.sources_job.is_some()
    }

    /// Whether an install, removal, whole-font download, source fetch, or user-requested change
    /// in system font availability is queued, running, or awaiting its next panel pass.
    /// Keep the panel while this is true so it can show the result when reopened.
    /// Subset previews and startup sharing do not count.
    pub fn is_busy(&self) -> bool {
        self.jobs.is_busy() || self.fetching_sources()
    }

    pub(crate) fn poll_sources(&mut self) {
        let Some(rx) = &self.sources_job else { return };
        match rx.try_recv() {
            Ok(Some(Ok(index))) => {
                self.sources_job = None;
                self.source_message = None;
                self.set_index(Ok(index));
            }
            Ok(Some(Err(e))) => {
                self.sources_job = None;
                self.source_message = Some((true, e.0));
            }
            Ok(None) => {
                self.sources_job = None;
                self.notice = Some(Problem::OnlyTheUser);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.sources_job = None,
        }
    }

    /// Starts the catalogue filtered to sans-serif families and to the language of `language` (a tag such as `de` or
    /// `pt-BR`; the most spoken language of the index with that ISO 639 code), or to English when the index has none for
    /// it. A host calls it once, after building the panel; the user changes both filters from there.
    pub fn use_default_filters(&mut self, language: &str) {
        let Ok(c) = &self.catalogue else { return };
        let code = language.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        let best = |code: &str| {
            c.index
                .languages()
                .iter()
                .enumerate()
                .filter(|(_, l)| !l.historical && l.id.split('_').next().is_some_and(|id| id.eq_ignore_ascii_case(code)))
                .max_by_key(|(_, l)| l.population)
                .map(|(i, _)| i)
        };
        self.query.category = Some(Category::SansSerif);
        self.query.language = best(&code).or_else(|| best("en"));
    }

    /// Whether the panel shows its own "Allow downloads" switch. A host with the switch in its own settings turns it
    /// off; the panel still offers to allow downloads where one is needed.
    pub fn show_downloads_switch(&mut self, show: bool) {
        self.downloads_switch = show;
    }

    /// Whether installed fonts have an Apply button, on their cards and on their styles in the details sheet. Off by
    /// default; a host with a document turns it on and applies the face [`FontsPanelOutput::apply`] reports.
    pub fn offer_apply(&mut self, offer: bool) {
        self.offers_apply = offer;
    }

    /// Whether the host can apply `face`: it offers Apply, and no job is about to remove the face's file.
    pub(crate) fn applies(&self, face: &FaceInfo) -> bool {
        self.offers_apply && !self.jobs.removing(face)
    }

    /// Whether injected input may download, install and remove fonts or update sources, on by default. A host whose
    /// automation is confined to folders of its own turns it off, as the font store is outside them. Whatever it says,
    /// injected input cannot grant download permission, add or remove a source, or change an existing sharing choice.
    /// Injected installs skip the OS user font folder. Stores that save sharing choices record Craft apps only for
    /// new families so they stay private after a restart, and preserve existing choices.
    /// Setting this to false also prevents the startup copy of shared families to the OS user font folder.
    /// Subset previews are fetched and cached according to the user's settings. Reading license and NOTICE texts
    /// creates no saved copy.
    pub fn allow_injected_installs(&mut self, allow: bool) {
        self.jobs.allow_injected_installs(allow);
    }

    /// Reads whether the running pass carries injected input: what it triggers acts for an automation client.
    pub(crate) fn note_injected(&mut self, ctx: &Context) {
        self.injected = WindowHost::of(ctx).injected_pass();
    }

    /// Whether the last change asked for was refused as injected input.
    pub(crate) fn refused(&self) -> bool {
        matches!(self.notice, Some(Problem::OnlyTheUser))
    }

    /// Whether this pass may not make a change because it carries injected input: never a `personal` one, which only
    /// the user makes, and another one as [`FontsPanel::allow_injected_installs`] says. The panel then says so.
    pub(crate) fn refuses_injected(&mut self, personal: bool) -> bool {
        self.refuses_request(self.injected, personal)
    }

    pub(crate) fn refuses_request(&mut self, injected: bool, personal: bool) -> bool {
        let refused = self.jobs.refuses(injected, personal);
        if refused {
            self.notice = Some(Problem::OnlyTheUser);
        } else if self.refused() {
            self.notice = None;
        }
        refused
    }

    /// Uses the host's selected document text for samples. Preview requests never derive codepoints from the
    /// selection. Installed and whole-font previews use the selection. Subset previews use it when a stock subset
    /// covers it, or show the typed sample or preset. Passing `None` restores the typed sample or preset for all faces.
    /// Scans at most the first 4,096 characters and shows up to 200 characters with whitespace runs collapsed to
    /// single spaces. Whitespace alone counts as `None`. A host calls this before each pass.
    pub fn set_selected_text(&mut self, text: Option<&str>) {
        self.selected_text = text.and_then(|text| {
            let mut shown = String::new();
            let mut left = SELECTED_TEXT_CHARS;
            let mut space = false;
            for c in text.chars().take(SELECTED_TEXT_SCAN_CHARS) {
                if c.is_whitespace() {
                    space = !shown.is_empty();
                    continue;
                }
                let takes = 1 + usize::from(space);
                if left < takes {
                    break;
                }
                if std::mem::take(&mut space) {
                    shown.push(' ');
                }
                shown.push(c);
                left -= takes;
                if left == 0 {
                    break;
                }
            }
            (!shown.is_empty()).then_some(shown)
        });
    }

    /// The panel's own settings: the sample text, preset and size, and whether the downloads note was closed.
    pub fn settings(&self) -> &FontsPanelSettings {
        &self.settings
    }

    /// Applies settings changed by the host outside this panel, without replacing its search, filters,
    /// selected family or pending jobs. The supplied settings take precedence over the initial Host read
    /// and are saved to the Host's section on the next view pass.
    pub fn set_settings(&mut self, settings: FontsPanelSettings) {
        self.settings = settings;
        // The host may have changed its stored section since our last view.
        self.saved = None;
        self.settings_loaded = true;
    }

    /// The current tab.
    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// Switch to `tab`.
    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
    }

    /// The source the catalogue shows (a source ID), or `None` for every source.
    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    /// Shows the catalogue families of the source `id` only (an ID of [`FontsPanel::source_counts`]), or of every
    /// source with `None`. The panel's Source filter shows the choice, and the user changes it from there.
    pub fn set_source(&mut self, id: Option<&str>) {
        self.source = id.map(str::to_owned);
    }

    /// Which catalogue families show by install state.
    pub fn show_filter(&self) -> ShowFilter {
        self.show
    }

    /// Shows the catalogue families of `filter`. The panel's Show filter shows the choice, and the user changes it from
    /// there.
    pub fn set_show_filter(&mut self, filter: ShowFilter) {
        self.show = filter;
    }

    /// Every source of the catalogue, in the index's order, with its families and how many of them are installed,
    /// whatever the filters. Empty while the index is unreadable.
    pub fn source_counts(&self) -> Vec<SourceCount> {
        let Ok(c) = &self.catalogue else { return Vec::new() };
        let mut counts: Vec<SourceCount> =
            c.index.sources().iter().map(|s| SourceCount { id: s.id.clone(), name: s.name.clone(), families: 0, installed: 0 }).collect();
        for f in c.index.families() {
            if let Some(count) = counts.iter_mut().find(|count| count.id == f.source) {
                count.families += 1;
                count.installed += usize::from(self.installs.installed(&f.source, &f.family));
            }
        }
        counts
    }

    /// The installed families, as the Installed tab lists them.
    pub fn installed(&self) -> &[InstalledFamily] {
        &self.installed
    }

    /// The catalogue's families for the current search and filters.
    pub fn results(&self) -> Vec<String> {
        let Ok(c) = &self.catalogue else { return Vec::new() };
        self.results.iter().filter_map(|&i| c.index.families().get(i)).map(|f| f.family.clone()).collect()
    }

    /// The family the details sheet shows.
    pub fn details_family(&self) -> Option<String> {
        match &self.detail {
            Some(Detail::Family(i)) => self.catalogue.as_ref().ok()?.index.families().get(*i).map(|f| f.family.clone()),
            Some(Detail::Installed(name, _)) => Some(name.clone()),
            None => None,
        }
    }

    pub(crate) fn open_detail(&mut self, detail: Detail) {
        self.detail = Some(detail);
        self.detail_cancels.clear();
        self.detail_injected = self.injected;
    }

    /// Has the user allowed downloads from Google Fonts? A suite-wide setting of the font store, off until they
    /// turn it on or confirm an install or preview.
    pub fn downloads_allowed(&self) -> bool {
        self.installer.downloads_allowed()
    }

    /// Turns downloads on or off, as the user's own action (a host's settings page, say). A failure also shows in
    /// the panel.
    pub fn set_downloads_allowed(&mut self, allowed: bool) -> Result<(), StoreError> {
        let result = self.installer.allow_downloads(allowed);
        self.consent = [None; 2];
        if let Err(e) = &result {
            self.notice = Some(Problem::DownloadSetting(e.0.clone()));
        } else if matches!(self.notice, Some(Problem::DownloadSetting(_) | Problem::OnlyTheUser)) {
            self.notice = None;
        }
        result
    }

    /// The consent, read from the store's settings file (which another Craft app can change) when the window regains
    /// focus and after the panel changes it itself.
    pub(crate) fn allowed(&mut self) -> bool {
        self.allowed_for(false)
    }

    pub(crate) fn allowed_for(&mut self, injected: bool) -> bool {
        let slot = if injected { 1 } else { 0 };
        *self.consent[slot].get_or_insert_with(|| jobs::download_installer(self.installer.as_ref(), injected).downloads_allowed())
    }

    /// Everything a pass reads before it draws: the settings from the Host (once), finished jobs, the installed fonts
    /// (read again when the window regains focus) and the results of the search.
    fn prepare(&mut self, host: Option<&Arc<Host>>, window_active: bool, ctx: &Context, words: &FontsPanelWords) {
        self.load_settings(host);
        self.share_installed_at_start(host);
        let (changed, finished_installs) = self.poll_jobs(ctx, words);
        let refocused = window_active && !self.window_active;
        if changed || refocused {
            self.check_left_in_place(host);
        }
        self.poll_left_in_place();
        if refocused {
            if self.catalog.is_ready() {
                self.catalog.rescan_if_changed();
            }
            self.consent = [None; 2];
            self.pending_copies = None;
            self.subsets.read_settings_soon();
        }
        self.window_active = window_active;
        self.refresh_installed();
        for (id, target) in finished_installs {
            let faces = self.installs.store_faces(&target.source, &target.family);
            self.failed_removals.retain(|failure| failure.job.id > id || !failure.job.removes_any(&faces));
        }
        self.refresh_results();
    }

    /// Reads the settings from the Host's section, once.
    fn load_settings(&mut self, host: Option<&Arc<Host>>) {
        if std::mem::replace(&mut self.settings_loaded, true) {
            return;
        }
        if let Some(host) = host {
            self.settings = host.setting();
            self.saved = Some(self.settings.clone());
        }
    }

    /// Writes the settings to the Host's section when the pass changed them.
    fn save_settings(&mut self, host: Option<&Arc<Host>>) {
        if let Some(host) = host
            && self.saved.as_ref() != Some(&self.settings)
        {
            host.set_setting(&self.settings);
            self.saved = Some(self.settings.clone());
        }
    }

    fn poll_jobs(&mut self, ctx: &Context, words: &FontsPanelWords) -> (bool, Vec<(u64, StoreKey)>) {
        let mut changed = false;
        let mut finished_installs = Vec::new();
        for Completed { mut job, result, removed } in self.jobs.poll() {
            let restore = result.is_none() || matches!(result, Some(Ok(Finished::Canceled)));
            self.failed_removals.retain_mut(|failure| {
                if failure.hidden_by != Some(job.id) {
                    return true;
                }
                failure.hidden_by = None;
                restore
            });
            let hidden_download = job.hidden_download.take();
            let Some(result) = result else {
                if let Some(failure) = hidden_download {
                    self.failed.entry(family_key(&job.source, &job.family)).or_insert(failure);
                }
                self.notice = Some(Problem::OnlyTheUser);
                continue;
            };
            if job.kind != Kind::Preview {
                self.pending_copies = None;
                changed = true;
            }
            let key = family_key(&job.source, &job.family);
            self.failed_removals.retain(|failure| !removed.iter().any(|removal| failure.job.removed_by(removal)));
            if job.kind == Kind::Install && !matches!(result, Ok(Finished::Canceled)) {
                finished_installs.push((job.id, StoreKey { source: job.source.clone(), family: job.family.clone() }));
            }
            for removal in &removed {
                if removal.whole {
                    self.retire_install_failures(removal);
                }
                let target = removal.target.as_ref();
                let issue = target.map_or_else(|| family_key("", &removal.family), |f| family_key(&f.source, &f.family));
                if self.system_font_issues.contains_key(&issue)
                    && !self.catalog.faces().iter().flat_map(|face| self.catalog.versions(face)).any(|face| {
                        face.source == Source::Store
                            && target.map_or_else(
                                || same_family_name(&face.family, &removal.family),
                                |f| face.path.as_ref().is_some_and(|path| path.starts_with(&f.dir)),
                            )
                    })
                {
                    self.system_font_issues.remove(&issue);
                }
            }
            match result {
                Ok(Finished::Installed { source, change }) => {
                    self.failed.remove(&key);
                    announce(ctx, words.font_installed.fill(&[("family", &job.family)]), Politeness::Polite);
                    if change.is_some() || job.share == Some(false) {
                        self.record_system_font_change(family_key(&source, &job.family), change);
                    }
                }
                Ok(Finished::Removed) => {}
                Ok(Finished::Switched(change)) => self.record_system_font_change(key, Some(change)),
                Ok(Finished::SharedAtStart { changes, interrupted }) => {
                    if interrupted {
                        self.shared_at_start = false;
                        ctx.request_repaint();
                    }
                    for (family, change) in changes {
                        self.record_system_font_change(family_key(&family.source, &family.family), Some(change));
                    }
                }
                Ok(Finished::Canceled) => {
                    announce(ctx, words.download_canceled.as_str(), Politeness::Polite);
                }
                Err(e) if job.kind == Kind::SystemFonts => self.notice = Some(Problem::SystemFonts(e.0)),
                Ok(Finished::Previewed(files)) => {
                    self.failed.remove(&key);
                    let mut faces = Vec::new();
                    for file in files {
                        match self.previews.add_bytes(file.bytes, Source::User, &PREVIEW_LIMITS) {
                            Ok(added) => faces.extend(added),
                            Err(e) => log::warn!("preview of {}: {e}", file.path),
                        }
                    }
                    self.previewed.insert(key, faces);
                }
                Err(e) => {
                    let action = match job.kind {
                        Kind::Install => Some(job.file.clone().map_or(RetryAction::Install(job.share), RetryAction::InstallFile)),
                        Kind::Preview => Some(RetryAction::Preview),
                        Kind::Remove | Kind::SystemFonts => None,
                    };
                    let retry = action.map(|action| Retry { target: StoreKey { source: job.source.clone(), family: job.family.clone() }, action });
                    log::warn!("{} ({:?}): {e}", job.family, job.kind);
                    let failure = Failure { kind: job.kind, error: e.0, retry };
                    if job.kind == Kind::Remove {
                        self.failed_removals.push(FailedRemoval { job, failure, hidden_by: None });
                    } else {
                        self.failed.insert(key, failure);
                    }
                }
            }
        }
        self.poll_sources();
        self.poll_legal();
        (changed, finished_installs)
    }

    fn check_left_in_place(&mut self, host: Option<&Arc<Host>>) {
        // A later job may have changed the list since the preceding check started.
        self.left_in_place_check = None;
        if self.left_in_place.is_empty() {
            return;
        }
        let mut paths = self.left_in_place.clone();
        let (tx, rx) = channel();
        self.left_in_place_check = Some(rx);
        let wake = self.jobs.waker();
        jobs::spawn(
            host,
            "font-copies",
            Box::new(move || {
                paths.retain(|_, files| {
                    files.retain(|file| !jobs::copy_is_missing(file));
                    !files.is_empty()
                });
                let _ = tx.send(paths);
                wake.wake();
            }),
        );
    }

    fn poll_left_in_place(&mut self) {
        let Some(check) = &self.left_in_place_check else { return };
        let paths = match check.try_recv() {
            Ok(paths) => paths,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.left_in_place_check = None;
                return;
            }
        };
        self.left_in_place_check = None;
        self.left_in_place = paths;
    }

    fn hide_removal_failures(&mut self, id: u64, faces: &[FaceInfo]) {
        for failure in &mut self.failed_removals {
            if failure.hidden_by.is_none() && failure.job.removes_any(faces) {
                failure.hidden_by = Some(id);
            }
        }
    }

    fn retire_install_failures(&mut self, removal: &RemoveRequest) {
        self.failed.retain(|key, failure| {
            failure.kind != Kind::Install
                || !key.split_once('\n').is_some_and(|(source, family)| {
                    if let Some(target) = &removal.target {
                        target.source == source && target.family.to_lowercase() == family
                    } else {
                        self.installs
                            .store_faces(source, family)
                            .iter()
                            .any(|face| face.path.as_ref().is_some_and(|path| removal.files.contains(path)))
                    }
                })
        });
    }

    fn record_system_font_change(&mut self, key: String, change: Option<SystemFontChange>) {
        let issue = match change {
            Some(SystemFontChange::Copied(Ok(MadeAvailable::Refused(conflicts)), _)) => SystemFontIssue::Refused(conflicts),
            Some(SystemFontChange::Withdrawn(Ok(files))) => {
                self.system_font_issues.remove(&key);
                if !files.is_empty() {
                    let previous = self.left_in_place.entry(key).or_default();
                    for file in files {
                        if !previous.contains(&file) {
                            previous.push(file);
                        }
                    }
                }
                return;
            }
            Some(SystemFontChange::Copied(Err(e), _)) => SystemFontIssue::CopyFailed(e.0),
            Some(SystemFontChange::Withdrawn(Err(e))) => SystemFontIssue::WithdrawalFailed(e.0),
            Some(SystemFontChange::ChoiceFailed(e)) => SystemFontIssue::ChoiceFailed(e.0),
            Some(SystemFontChange::ChoiceSaved) => {
                if matches!(self.system_font_issues.get(&key), Some(SystemFontIssue::ChoiceFailed(_))) {
                    self.system_font_issues.remove(&key);
                }
                return;
            }
            Some(SystemFontChange::Copied(Ok(MadeAvailable::Done), missing)) => {
                self.system_font_issues.remove(&key);
                if let std::collections::hash_map::Entry::Occupied(mut entry) = self.left_in_place.entry(key) {
                    entry.get_mut().retain(|path| !missing.contains(path));
                    if entry.get().is_empty() {
                        entry.remove();
                    }
                }
                return;
            }
            None => {
                self.system_font_issues.remove(&key);
                return;
            }
        };
        self.system_font_issues.insert(key, issue);
    }

    pub(crate) fn removal_failure(&self, faces: &[FaceInfo]) -> Option<&Failure> {
        self.failed_removals
            .iter()
            .rev()
            .find_map(|failure| (failure.hidden_by.is_none() && failure.job.removes_any(faces)).then_some(&failure.failure))
    }

    pub(crate) fn installed_failure(&self, family: &InstalledFamily) -> Option<&Failure> {
        self.removal_failure(&family.faces).or_else(|| {
            family
                .faces
                .iter()
                .filter_map(|face| self.installs.owner(face))
                .find_map(|key| self.failed.get(&family_key(&key.source, &key.family)).filter(|failure| failure.kind == Kind::Install))
        })
    }

    /// Retries with the origin of the Retry click. If the host disables injected installs, it refuses an injected
    /// Retry but still accepts a person's click. A person's retry uses their sharing default unless the request
    /// specifies a choice or the family already has one.
    ///
    /// A request waiting at a prompt keeps the origin of the input that made it.
    pub(crate) fn retry(&mut self, host: Option<&Arc<Host>>, retry: Retry) {
        let Retry { target, action } = retry;
        let pending = self.index().and_then(|index| {
            let (i, family) =
                index.families().iter().enumerate().find(|(_, f)| f.source == target.source && same_family_name(&f.family, &target.family))?;
            match action {
                RetryAction::Install(share) => Some(Pending::Install(i, share)),
                RetryAction::InstallFile(path) => family.files.iter().any(|file| file.path == path).then_some(Pending::InstallFile(i, path)),
                RetryAction::Preview => Some(Pending::Preview(i)),
            }
        });
        if let Some(pending) = pending {
            self.ask(host, pending);
        } else if let Some(failure) = self.failed.get_mut(&family_key(&target.source, &target.family)) {
            failure.retry = None;
        }
    }

    /// Sets "Keep fonts in Craft apps only": what a plain Install does from now on. Installed families keep their
    /// choice.
    pub(crate) fn set_craft_apps_only(&mut self, on: bool) {
        if self.refuses_injected(true) {
            return;
        }
        if let Err(e) = self.installer.set_craft_apps_only(on) {
            self.notice = Some(Problem::CraftAppsOnly(e.0));
        } else if matches!(self.notice, Some(Problem::CraftAppsOnly(_))) {
            self.notice = None;
        }
        self.craft_apps_only = self.installer.craft_apps_only();
    }

    /// Makes a store family available to all apps or keeps it in Craft apps only, as a job, and records that as its
    /// choice.
    pub(crate) fn set_available_to_all(&mut self, host: Option<&Arc<Host>>, key: StoreKey, files: Vec<PathBuf>, on: bool) {
        if self.refuses_injected(true) {
            return;
        }
        let request = Request::AvailableToAll(key, files, on, self.injected);
        let _ = self.start_job(host, request, None);
    }

    fn start_job(&mut self, host: Option<&Arc<Host>>, request: Request, hidden_download: Option<Failure>) -> Option<u64> {
        self.jobs.start(host, Arc::clone(&self.installer), Arc::clone(&self.catalog), request, &self.left_in_place, hidden_download)
    }

    /// Once per start, copies the store families whose choice is the OS user font folder and that aren't all there
    /// yet (installed before installs copied, say), as a job. A host that keeps injected installs out does not start it,
    /// as an automation client may have opened the panel.
    fn share_installed_at_start(&mut self, host: Option<&Arc<Host>>) {
        if self.jobs.refuses(true, false) || std::mem::replace(&mut self.shared_at_start, true) {
            return;
        }
        if self.installer.available_to_all_supported() {
            let _ = self.start_job(host, Request::ShareAtStart, None);
        }
    }

    fn refresh_installed(&mut self) {
        if !self.catalog.is_ready() {
            return;
        }
        let generation = self.catalog.generation();
        if self.installed_generation == Some(generation) {
            return;
        }
        self.installed_generation = Some(generation);
        self.pending_copies = None;
        let faces = self.catalog.faces();
        self.installed = group(&faces);
        self.installs = Installs::new(&self.installed, self.installer.installed_families());
    }

    fn refresh_results(&mut self) {
        let Ok(c) = &self.catalogue else { return };
        let key = (self.query.clone(), self.show, self.source.clone(), self.installed_generation);
        if self.results_for.as_ref() == Some(&key) {
            return;
        }
        let from = |i: usize, source: &Option<String>| source.as_ref().is_none_or(|s| c.index.families().get(i).is_some_and(|f| &f.source == s));
        let installed = |i: usize| c.index.families().get(i).is_some_and(|f| self.installs.installed(&f.source, &f.family));
        let shows = |show: ShowFilter, i: usize| match show {
            ShowFilter::All => true,
            ShowFilter::Installed => installed(i),
            ShowFilter::NotInstalled => !installed(i),
        };
        let any_category = Query { category: None, ..self.query.clone() };
        let mut by_category = [0usize; 6];
        let mut by_state = [0usize; 3];
        for i in c.search.families(&c.index, &any_category) {
            let Some(f) = c.index.families().get(i) else { continue };
            let in_category = self.query.category.is_none_or(|q| categories(f).any(|fc| fc == q));
            if !from(i, &self.source) {
                continue;
            }
            if shows(self.show, i) {
                by_category[0] += 1;
                for fc in categories(f) {
                    if let Some(pos) = Category::ALL.iter().position(|x| *x == fc) {
                        by_category[pos + 1] += 1;
                    }
                }
            }
            if in_category {
                by_state[0] += 1;
                by_state[if installed(i) { 1 } else { 2 }] += 1;
            }
        }
        self.category_counts = by_category;
        self.show_counts = by_state;
        self.results = c.search.families(&c.index, &self.query).into_iter().filter(|&i| shows(self.show, i) && from(i, &self.source)).collect();
        self.results_for = Some(key);
    }

    /// The installed families the Installed tab shows, by position in [`FontsPanel::installed`].
    pub(crate) fn installed_shown(&mut self, folder: &Folder) -> Vec<usize> {
        let key = (self.installed_text.clone(), self.origin, self.installed_generation);
        if self.installed_shown.1.as_ref() != Some(&key) {
            let matcher = Matcher::new(folder, &self.installed_text);
            let shown = (0..self.installed.len())
                .filter(|&i| {
                    let Some(f) = self.installed.get(i) else { return false };
                    let origin = match self.origin {
                        Origin::All => true,
                        Origin::System => f.source != Source::Store,
                        Origin::Store => f.source == Source::Store,
                    };
                    origin && matcher.score(&f.name).is_some()
                })
                .collect();
            self.installed_shown = (shown, Some(key));
        }
        self.installed_shown.0.clone()
    }

    /// The typed sample or preset for a family with `scripts` and index sample `own`.
    pub(crate) fn sample_for<'a>(&self, own: Option<&str>, scripts: impl IntoIterator<Item = &'a str>) -> String {
        if !self.settings.sample.trim().is_empty() {
            return self.settings.sample.clone();
        }
        match self.settings.preset {
            Preset::Alphabet => samples::ALPHABET.to_owned(),
            Preset::Numerals => samples::NUMERALS.to_owned(),
            Preset::Sentence => {
                let language = self.catalogue.as_ref().ok().zip(self.query.language).and_then(|(c, l)| c.index.languages().get(l));
                language.and_then(|l| samples::for_language(&l.id)).or(own).unwrap_or_else(|| samples::for_scripts(scripts)).to_owned()
            }
        }
    }

    /// Runs `pending` if downloads are allowed, or asks first. An install whose family's name, or one of its PostScript
    /// names, is installed already asks about that first ([`SameName`]).
    pub(crate) fn ask(&mut self, host: Option<&Arc<Host>>, pending: Pending) {
        let injected = self.injected;
        if self.refuses_download(injected, &pending) {
            return;
        }
        if matches!(pending, Pending::Install(..) | Pending::InstallFile(..)) {
            let family = self.index().and_then(|index| index.families().get(pending.family()).cloned());
            if let Some(family) = family {
                // An install of another source's family of the name that hasn't ended isn't in `installs` yet.
                if let Some(job) = self.jobs.installing_elsewhere(&family.source, &family.family) {
                    self.same_name = Some((SameName::Busy(pending, job.source.clone(), Kind::Install), injected));
                    return;
                }
                if let Some(clash) = self.installs.clash(&family) {
                    let question = match clash {
                        Clash::Outside => SameName::Outside(pending),
                        Clash::Store(others) => match self.jobs.installing_any(&others) {
                            Some(job) => SameName::Busy(pending, job.source.clone(), Kind::Install),
                            None => {
                                let removing =
                                    others.iter().find(|key| self.installs.removal(key).is_some_and(|removal| self.jobs.pending_removal(&removal)));
                                if let Some(key) = removing {
                                    SameName::Busy(pending, key.source.clone(), Kind::Remove)
                                } else {
                                    SameName::Replace { install: pending, others }
                                }
                            }
                        },
                    };
                    self.same_name = Some((question, injected));
                    return;
                }
            }
        }
        self.consent(host, pending, injected);
    }

    /// Runs `pending` if downloads are allowed, or asks for the consent first.
    fn consent(&mut self, host: Option<&Arc<Host>>, pending: Pending, injected: bool) {
        if self.refuses_download(injected, &pending) {
            return;
        }
        if jobs::download_installer(self.installer.as_ref(), injected).downloads_allowed() {
            self.download(host, pending, injected);
        } else {
            self.asking = Some((pending, injected));
        }
    }

    fn refuses_download(&mut self, injected: bool, pending: &Pending) -> bool {
        let personal = pending.personal()
            || (injected
                && matches!(pending.download(), Pending::Install(..) | Pending::InstallFile(..))
                && jobs::install_requires_user(self.installer.as_ref(), self.installer.for_automation()));
        self.refuses_request(injected, personal)
    }

    /// Confirms a replacement, removing the other sources' families and installing as one job after download consent.
    fn answer_same_name(&mut self, host: Option<&Arc<Host>>, automation_command: bool) {
        if !matches!(self.same_name, Some((SameName::Replace { .. }, _))) {
            return;
        }
        let Some((SameName::Replace { install, others }, injected)) = self.same_name.take() else { return };
        let removals = others.iter().filter_map(|key| self.installs.removal(key)).collect();
        self.consent(host, Pending::Replace(Box::new(install), removals), injected || self.injected || automation_command);
    }

    /// The name of the source `id` as the panel shows it.
    fn source_name_of(&self, id: &str) -> String {
        let index = self.index();
        index.as_deref().and_then(|index| index.source(id)).map_or_else(|| id.to_owned(), |s| s.name.clone())
    }

    fn download(&mut self, host: Option<&Arc<Host>>, pending: Pending, injected: bool) {
        let Ok(c) = &self.catalogue else { return };
        let index = Arc::clone(&c.index);
        let Some(f) = index.families().get(pending.family()) else { return };
        let hidden_download = self.failed.remove(&family_key(&f.source, &f.family));
        let faces = if matches!(pending.download(), Pending::Install(..) | Pending::InstallFile(..)) {
            self.installs.store_faces(&f.source, &f.family)
        } else {
            Vec::new()
        };
        if let Some(id) = self.start_job(host, request_of(index, pending, injected), hidden_download) {
            self.hide_removal_failures(id, &faces);
        }
    }

    /// Removes store files: a whole family, or the files of some of its styles.
    pub(crate) fn remove(&mut self, host: Option<&Arc<Host>>, family: &str, faces: &[FaceInfo], whole: bool) {
        if self.refuses_injected(false) || faces.iter().any(|face| self.jobs.removing(face)) {
            return;
        }
        let mut files: Vec<_> = faces.iter().filter(|f| f.source == Source::Store).filter_map(|f| f.path.clone()).collect();
        files.sort();
        files.dedup();
        if files.is_empty() {
            self.notice = Some(Problem::NoFilesToRemove);
            return;
        }
        if matches!(self.notice, Some(Problem::NoFilesToRemove)) {
            self.notice = None;
        }
        let mut request = RemoveRequest::new(family, files, whole);
        if whole {
            request.target = self.installs.owner_of_files(&request.files).cloned();
        }
        if let Some(id) = self.start_job(host, Request::Remove(request, self.injected), None) {
            self.hide_removal_failures(id, faces);
        }
    }

    pub(crate) fn index(&self) -> Option<Arc<Index>> {
        self.catalogue.as_ref().ok().map(|c| Arc::clone(&c.index))
    }

    /// The consent prompt for `pending`: its title and message, the file's size in the user's units and, for a source
    /// the user added, the server the file comes from.
    fn consent_text(&self, pending: &Pending, words: &FontsPanelWords, units: &craft_ui::runtime::env::Units) -> Option<(String, String)> {
        let Ok(c) = &self.catalogue else { return None };
        let family = c.index.families().get(pending.family())?;
        let pending = pending.download();
        let file = match pending {
            Pending::InstallFile(_, path) => family.files.iter().find(|f| &f.path == path),
            _ => family.files.first(),
        };
        let files: Vec<&FontFile> = match pending {
            Pending::InstallFile(..) => file.into_iter().collect(),
            _ => family.files.iter().collect(),
        };
        // A file with no URL of its own comes from its archive: an archive whose size any of its files gives counts
        // that size once; the files of one without a size count their own.
        let archive_only = |f: &FontFile| f.archive.as_ref().filter(|_| c.index.file_urls(family, f).is_empty()).map(|a| a.sha256.clone());
        let mut sized: HashMap<String, u64> = HashMap::new();
        for f in &files {
            if let (Some(sha), Some(n)) = (archive_only(f), f.archive.as_ref().and_then(|a| a.size)) {
                sized.entry(sha).or_insert(n);
            }
        }
        let mut size: u64 = sized.values().sum();
        for f in &files {
            if !archive_only(f).is_some_and(|sha| sized.contains_key(&sha)) {
                size = size.saturating_add(f.size);
            }
        }
        let (source, curated) = source_label(&c.index, family);
        // A curated source's files come through its repository's CDN; a source the user added can point anywhere, so
        // the prompt names the server: the first URL's, else the archive's.
        let host = file.filter(|_| !curated).and_then(|f| {
            let url = c.index.file_urls(family, f).into_iter().next().or_else(|| f.archive.as_ref().map(|a| a.url.clone()))?;
            url_host(&url).map(str::to_owned)
        });
        let size = units.file_size(size);
        let args = [("family", family.family.as_str()), ("size", size.as_str()), ("source", source), ("host", host.as_deref().unwrap_or(""))];
        let text = match &host {
            None => words.consent_text.fill(&args),
            Some(_) => words.consent_text_host.fill(&args),
        };
        Some((words.consent_title.fill(&[("source", source)]), text))
    }
}

/// The job that runs `pending` over `index`.
fn request_of(index: Arc<Index>, pending: Pending, injected: bool) -> Request {
    match pending {
        Pending::Install(i, share) => Request::Install(index, i, share, injected),
        Pending::InstallFile(i, path) => Request::InstallFile(index, i, path, injected),
        Pending::Preview(i) => Request::Preview(index, i, injected),
        Pending::Replace(install, removals) => Request::Replace(removals, Box::new(request_of(index, *install, injected))),
    }
}

/// The panel's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui::contract::CommandSet)]
#[command(prefix = "fonts", scope = "fonts")]
#[non_exhaustive]
pub enum FontsCommand {
    /// Move the keyboard focus to the search field.
    #[command(label = "Find", icon = "search", default = "Cmd+F")]
    Find,
    /// While an install asks about a family of the same name from another source: remove that family and install.
    #[command(label = "Replace Installed Font")]
    ReplaceInstalled,
    /// While an install asks about a family of the same name: install nothing.
    #[command(label = "Keep Installed Font")]
    KeepInstalled,
}

/// What [`FontsPanelView::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct FontsPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// The installed face whose Apply was pressed, for the host to set on its document. Only with
    /// [`FontsPanel::offer_apply`].
    pub apply: Option<FaceInfo>,
}

impl Outcome for FontsPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The Fonts panel over a [`FontsPanel`]: the Installed and Browse tabs with a search field across the top, the
/// filters at the reading start, the toolbar for the sample and the list of family cards. A press or Enter on a card
/// opens its details sheet; the download consent is a prompt. A panel less than 560 points wide stacks its parts, and
/// its Filters button shows the filters in place of the list.
///
/// - **Keys.** The Find command (Cmd or Ctrl+F) focuses the search field. The cards are one Tab stop: Up and Down move
///   between them, Enter opens the focused one. Escape closes the details sheet, and answers the consent prompt with
///   Cancel; Enter answers it with Download.
/// - **State.** The model is the host's [`FontsPanel`]; the view keeps nothing of its own between passes.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct FontsPanelView<'a> {
    panel: &'a mut FontsPanel,
}

impl<'a> FontsPanelView<'a> {
    /// The view of `panel`.
    pub fn new(panel: &'a mut FontsPanel) -> Self {
        FontsPanelView { panel }
    }

    /// Shows the panel, filling the room it is given.
    pub fn show(self, ui: &mut Ui) -> FontsPanelOutput {
        let panel = self.panel;
        let ctx = ui.ctx().clone();
        panel.note_injected(&ctx);
        let refused_before = panel.refused();
        panel.jobs.wake_with(|| Wake::new(move || ctx.request_repaint()));
        let env = Env::of(ui);
        let view = env.view();
        let words = env.words::<FontsPanelWords>();
        let browse = env.words::<FontsBrowseWords>();
        let texts = Texts { panel: &words, browse: &browse, format: view.format() };
        let host = view.host().cloned();
        panel.prepare(host.as_ref(), view.shell().window.active, ui.ctx(), &words);
        let search = ui.scope_id().with("search");
        let folder = env.folder();
        let wake = panel.jobs.waker();
        let width = ui.available_width();
        let panes = if width < WIDE_PANEL { &NARROW_PANES } else { &PANES };
        let column = width < COLUMN_PANEL;
        let mut begun = false;
        let mut shown = Stack::new().fill().label(words.panel.clone()).command_scope(FontsCommand::SCOPE).show(ui, |ui, root| {
            if !std::mem::replace(&mut begun, true) {
                panel.subsets.begin(root.now(), &wake);
            }
            while let Some((command, fired)) = root.take_command::<FontsCommand>() {
                match command {
                    FontsCommand::Find => {
                        // A search shows its results, which the filters of a narrow panel cover.
                        panel.filters_open = false;
                        focus::request(ui.ctx(), FocusTarget::Id(search));
                    }
                    FontsCommand::ReplaceInstalled => panel.answer_same_name(host.as_ref(), fired.source == FireSource::Automation),
                    FontsCommand::KeepInstalled => panel.same_name = None,
                }
            }
            let replacing = matches!(panel.same_name, Some((SameName::Replace { .. }, _)));
            root.publish(FontsCommand::Find, CommandState::new());
            root.publish(FontsCommand::ReplaceInstalled, CommandState::new().enabled(replacing));
            root.publish(FontsCommand::KeepInstalled, CommandState::new().enabled(panel.same_name.is_some()));
            if column {
                panel.column_top_bar(ui, &browse, texts.format, search);
                if panel.filters_open {
                    panel.problem_notice(ui, texts.panel);
                    panel.filters(ui, &texts);
                    return None;
                }
                return panel.main(ui, &texts, &folder, host.as_ref(), true);
            }
            panel.top_bar(ui, &browse, texts.format, search);
            let shown = Grid::new(panes).fill().show(ui, |ui, _| {
                panel.filters(ui, &texts);
                panel.main(ui, &texts, &folder, host.as_ref(), false)
            });
            shown.inner.flatten()
        });
        // A measuring run has no rows on screen, and a pass that runs again may have the wrong ones.
        let rerun = craft_ui::runtime::frame::will_rerun(ui.ctx());
        let real = shown.settle(|_, visible| (!rerun).then(|| panel.request_subsets(visible.take()))).flatten().is_some();
        if panel.detail.is_some() {
            if DetailsSheet::new(panel).show(ui).closed {
                panel.detail = None;
            }
        } else {
            if real {
                panel.subsets.request_detail(None, &[]);
            }
            panel.detail_axes.clear();
            panel.pending_copies = None;
        }
        if let Some(seconds) = panel.subsets.next_wake() {
            craft_ui::runtime::frame::request_repaint_after(ui.ctx(), seconds);
        }
        panel.same_name_prompt(ui, &env, &words, host.as_ref());
        panel.consent_prompt(ui, &env, &words, host.as_ref());
        if panel.refused() != refused_before {
            ui.ctx().request_repaint();
        }
        panel.save_settings(host.as_ref());
        let apply = panel.applied.take().filter(|face| panel.applies(face));
        FontsPanelOutput { response: shown.output, apply }
    }
}

impl FontsPanel {
    /// The question about a family of the same name, while an install waits for its answer: Replace or Cancel, or OK
    /// where nothing can be replaced. Its answers run [`FontsCommand::ReplaceInstalled`]'s and
    /// [`FontsCommand::KeepInstalled`]'s work.
    fn same_name_prompt(&mut self, ui: &mut Ui, env: &Env, words: &FontsPanelWords, host: Option<&Arc<Host>>) {
        let Some((question, _)) = self.same_name.clone() else { return };
        let (SameName::Replace { install: pending, .. } | SameName::Outside(pending) | SameName::Busy(pending, ..)) = &question;
        let Some(family) = self.index().and_then(|index| index.families().get(pending.family()).cloned()) else {
            self.same_name = None;
            return;
        };
        let source = self.source_name_of(&family.source);
        let common = env.words::<CommonWords>();
        let name = family.family.as_str();
        // The question decides whether the prompt shows, so it opens again for the next install.
        let mut open = true;
        let out = match &question {
            SameName::Replace { others, .. } => {
                // Everything Replace removes: a source's name for a family of this name, else "Family (Source)".
                let mut named: Vec<String> = Vec::new();
                for key in others {
                    let source_name = self.source_name_of(&key.source);
                    let entry = if same_family_name(&key.family, name) { source_name } else { format!("{} ({source_name})", key.family) };
                    if !named.contains(&entry) {
                        named.push(entry);
                    }
                }
                let installed = named.join(", ");
                let text = words.replace_text.fill(&[("family", name), ("installed", &installed), ("source", &source)]);
                let answers =
                    [FooterButton::new(words.replace.clone(), DialogRole::Accept), FooterButton::new(common.cancel.clone(), DialogRole::Cancel)];
                Prompt::new(Label::from(words.replace_title.fill(&[("family", name)])), Label::from(text))
                    .answers(answers)
                    .opened(Bind::bound(&mut open))
                    .show(ui)
            }
            SameName::Outside(_) | SameName::Busy(..) => {
                let text = match &question {
                    SameName::Busy(_, other, Kind::Remove) => {
                        let installed = self.source_name_of(other);
                        words.same_name_removing_text.fill(&[("installed", &installed)])
                    }
                    SameName::Busy(_, other, _) => {
                        let installed = self.source_name_of(other);
                        words.same_name_busy_text.fill(&[("family", name), ("installed", &installed), ("source", &source)])
                    }
                    _ => words.same_name_text.fill(&[("family", name), ("source", &source)]),
                };
                let answers = [FooterButton::new(common.ok.clone(), DialogRole::Accept)];
                Prompt::new(Label::from(words.same_name_title.fill(&[("family", name)])), Label::from(text))
                    .answers(answers)
                    .opened(Bind::bound(&mut open))
                    .show(ui)
            }
        };
        match (out.picked, &question) {
            (Some(0), SameName::Replace { .. }) => self.answer_same_name(host, false),
            (Some(_), _) => self.same_name = None,
            (None, _) if !open => self.same_name = None,
            (None, _) => {}
        }
    }

    /// The download consent, while a download waits for the user's answer.
    fn consent_prompt(&mut self, ui: &mut Ui, env: &Env, words: &FontsPanelWords, host: Option<&Arc<Host>>) {
        let Some((pending, injected)) = self.asking.clone() else { return };
        let Some((title, text)) = self.consent_text(&pending, words, &env.units()) else { return };
        let common = env.words::<CommonWords>();
        let answers =
            [FooterButton::new(words.consent_allow.clone(), DialogRole::Accept), FooterButton::new(common.cancel.clone(), DialogRole::Cancel)];
        // The waiting download decides whether the prompt shows, so it opens again for the next one.
        let mut open = true;
        let out = Prompt::new(Label::from(title), Label::from(text))
            .paragraph(words.consent_note.clone())
            .answers(answers)
            .opened(Bind::bound(&mut open))
            .show(ui);
        match out.picked {
            Some(0) => {
                self.asking = None;
                if !self.refuses_request(self.injected, true)
                    && !self.refuses_download(injected, &pending)
                    && self.set_downloads_allowed(true).is_ok()
                {
                    self.consent(host, pending, injected);
                }
            }
            Some(_) => self.asking = None,
            None if !open => self.asking = None,
            None => {}
        }
    }
}
