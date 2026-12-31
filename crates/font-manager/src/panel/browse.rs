//! The tabs and search, the filters, the sample text, the messages over the list and the list of family cards.

#[cfg(feature = "suite")]
pub(crate) mod stories;

pub(crate) mod cards;
pub(crate) mod parts;

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use craft_behavior::overlay::{Align, MinWidth, Side};
use craft_behavior::{ColumnWidth, DisplayOrder, Flow, IconId, ItemSource, Metrics, Proposal, Selection, SelectionChange, SpanLayout};
use craft_host::Host;
use craft_i18n::{CalendarDate, DateTime, Folder, Format, TimeZone};
use craft_theme::Contrast;
use craft_theme::variant::Tone;
use craft_ui::buttons::{Button, IconButton, Link};
use craft_ui::choice::Checkbox;
use craft_ui::contract::overlay::{Anchor, Place};
use craft_ui::contract::{
    Access, Bind, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, Entry, Gap, ItemOutput,
    LeastWidth, MeasureCx, Name, NoValue, Outcome, Pad, PadEdges, PartsCx, Politeness, Props as _, Role, RowAlign, Scroll, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Sizing, clicked,
};
use craft_ui::display::{Divider, PlaceholderBlock, PlaceholderSize, Progress, Shade, Spinner, Text};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::{List, ListRow};
use craft_ui::menu::Menu;
use craft_ui::notices::{Notice, NoticeAction, NoticeCardLook, NoticeIcon, NoticeLayout};
use craft_ui::pickers::Select;
use craft_ui::popover::Popover;
use craft_ui::primitives::{IconSpec, TextRun};
use craft_ui::runtime::access::PopupKind;
use craft_ui::runtime::env::{Env, Label, Overrides, UnitKind, Units, with_env};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::style::{ComponentStyle, Ink, RuleKind, Stateful, StyleCx, TextLook, TypeRole, Variant};
use craft_ui::tabs::{DialogTabLook, Tab as TabItem, TabStrip, TextTabHeight};
use craft_ui::text::TextField;
use egui::{Id, Pos2, Rect, Response, Ui, Vec2};

use crate::Source;
use crate::index::{Category, Family, Index, ProblemKind, SourceProblem, source_label};
use crate::installed::{InstalledFamily, same_family_name};
use crate::panel::app::{
    Detail, FontsPanel, FontsPanelWords, Origin, Pending, Preset, Removing, ShowFilter, Tab, category_label, family_key, regular, source_name,
    style_count,
};
use crate::panel::faces::Owner;
use crate::panel::jobs::{Kind, Running};
use crate::panel::samples;
use crate::panel::specimen::{FontSample, HeldFace};
use crate::panel::subsets::{Row as SubsetRow, Subsets};

use cards::CardPlaceholder;
use parts::{ConsentAnswers, FiltersButton};

/// The most source problems the panel spells out.
const SOURCE_NOTICES: usize = 4;

/// The last year [`issued_date`] writes.
const LAST_ISSUED_YEAR: i64 = 262_142;

/// What `problem` of `index` says: what became of a check for a newer font list, or why a source couldn't be loaded.
pub(crate) fn problem_text(browse: &FontsBrowseWords, index: &Index, problem: &SourceProblem) -> Label {
    match problem.kind {
        ProblemKind::Source => Label::from(browse.source_error.fill(&[("source", problem.name.as_str()), ("error", problem.error.as_str())])),
        ProblemKind::Unreachable => match index.issued() {
            Some(issued) => Label::from(browse.list_unreachable_dated.fill(&[("date", &issued_date(issued))])),
            None => browse.list_unreachable.clone(),
        },
        ProblemKind::NotVerified => browse.list_not_verified.clone(),
        ProblemKind::Rollback => browse.list_rollback.clone(),
        ProblemKind::NeedsNewerApp => browse.list_needs_app.clone(),
        _ => browse.list_incomplete.clone(),
    }
}

/// The UTC day a font list was issued, `YYYY-MM-DD` in every language. A year past 9999 has a `+` before it, and a day
/// after [`LAST_ISSUED_YEAR`] is empty.
pub(crate) fn issued_date(unix: u64) -> String {
    let Ok(unix) = i64::try_from(unix) else { return String::new() };
    let CalendarDate { year, month, day } = DateTime::from_unix(unix, TimeZone::Utc).date;
    match year {
        ..=9999 => format!("{year:04}-{month:02}-{day:02}"),
        10_000..=LAST_ISSUED_YEAR => format!("{year:+}-{month:02}-{day:02}"),
        _ => String::new(),
    }
}
/// How often a pass is asked for while the installed fonts are being read.
pub(crate) const SCAN_POLL_SECONDS: f64 = 0.1;

/// The sample size bounds in points.
const SAMPLE_POINTS: std::ops::RangeInclusive<f64> = 12.0..=120.0;

/// How many placeholder cards stand for the list while it loads.
const PLACEHOLDERS: usize = 6;

/// A toolbar at least this wide holds the sample text and its size beside the search; a narrower one shows them in a
/// popover.
const INLINE_SAMPLE: f32 = 340.0;
/// Such a toolbar's fields: the search, the sample text, and the sample's size. The first two share what the size leaves,
/// however little: at their usual widths the fields would stand one under another.
const INLINE_TOOLBAR: [ColumnWidth; 3] = [ColumnWidth::fill(4.0).giving_way(), ColumnWidth::fill(3.0).giving_way(), ColumnWidth::Fixed(132.0)];

pub use cards::{CardData, CardEvent, CardKey, CardKeys, CardState, FamilyCard, FamilyCardStyle, FamilyCards, FamilyCardsStyle};
pub use parts::{ConsentAnswersStyle, FiltersButtonStyle};

craft_ui::words! {
    /// The words of the panel's tabs, filters, toolbar, notes and family cards.
    pub struct FontsBrowseWords {
        tabs: "fontsBrowse.tabs" = "Fonts";
        tab_browse: "fontsBrowse.tabBrowse" = "Browse";
        tab_installed: "fontsBrowse.tabInstalled" = "Installed";
        search: "fontsBrowse.search" = "Search";
        search_catalogue: "fontsBrowse.searchCatalogue" = "Search fonts";
        search_installed: "fontsBrowse.searchInstalled" = "Search installed fonts";
        filters: "fontsBrowse.filters" = "Filters";
        /// The Filters button's tooltip while filters are on.
        filters_on: count "fontsBrowse.filtersOn" = "Filters: {n} on" | "Filters: {n} on";
        allow_downloads: "fontsBrowse.allowDownloads" = "Allow Downloads";
        allow_font_downloads: "fontsBrowse.allowFontDownloads" = "Allow font downloads";
        downloads_hint: "fontsBrowse.downloadsHint" = "From each font's source, only when you install or preview a font.";
        craft_apps_only: "fontsBrowse.craftAppsOnly" = "Keep fonts in Craft apps only";
        craft_apps_only_hint: "fontsBrowse.craftAppsOnlyHint" = "Off: Install also copies fonts to your system's fonts folder, for all apps. Fonts already installed keep their own setting.";
        category: "fontsBrowse.category" = "Category";
        all_categories: "fontsBrowse.allCategories" = "All categories";
        language: "fontsBrowse.language" = "Language";
        any_language: "fontsBrowse.anyLanguage" = "Any language";
        script: "fontsBrowse.script" = "Script";
        any_script: "fontsBrowse.anyScript" = "Any script";
        source: "fontsBrowse.source" = "Source";
        all_sources: "fontsBrowse.allSources" = "All sources";
        hide_installed: "fontsBrowse.hideInstalled" = "Hide installed fonts";
        installed: "fontsBrowse.installed" = "Installed";
        clear_filters: "fontsBrowse.clearFilters" = "Clear Filters";
        installed_note: "fontsBrowse.installedNote" = "Every Craft app uses the fonts in the font store. System fonts are added and removed with your system's own font tools.";
        sentence: "fontsBrowse.sentence" = "Sentence";
        alphabet: "fontsBrowse.alphabet" = "Alphabet";
        numerals: "fontsBrowse.numerals" = "Numerals";
        /// What the Sample field says while the sample is the user's text and none of its presets.
        your_text: "fontsBrowse.yourText" = "Your text";
        sample_text: "fontsBrowse.sampleText" = "Sample Text";
        text: "fontsBrowse.text" = "Text";
        selected_text: "fontsBrowse.selectedText" = "Selected text";
        size: "fontsBrowse.size" = "Size";
        downloads_off: "fontsBrowse.downloadsOff" = "Downloads are off";
        installs_off_text: "fontsBrowse.installsOffText" = "Nothing is installed until you allow downloads.";
        offline: "fontsBrowse.offline" = "You're offline";
        offline_text: "fontsBrowse.offlineText" = "Samples load when you reconnect.";
        previews_unavailable: "fontsBrowse.previewsUnavailable" = "Font previews are unavailable";
        previews_unreachable: template "fontsBrowse.previewsUnreachable" = "Can't reach the preview server {server}: {error}. Check the address in Settings → Advanced.";
        downloads_off_text: "fontsBrowse.downloadsOffText" = "Fonts that aren't installed show a sample once you preview them. Nothing is downloaded until you allow it.";
        cards: "fontsBrowse.cards" = "Families";
        /// `{shown}` of `{total}` families are left by the search and the filters.
        narrowed: template "fontsBrowse.narrowed" = "{shown} of {total} families";
        no_match: "fontsBrowse.noMatch" = "No fonts match";
        no_match_text: template "fontsBrowse.noMatchText" = "No fonts match “{text}”";
        filters_narrow: "fontsBrowse.filtersNarrow" = "Filters are narrowing the list. Clear them to search every font.";
        clear_search_text: "fontsBrowse.clearSearchText" = "Clear Search";
        list_damaged: "fontsBrowse.listDamaged" = "Can't open the font list";
        list_damaged_text: "fontsBrowse.listDamagedText" = "The list on this computer is damaged. Your installed fonts still work.";
        show_installed: "fontsBrowse.showInstalled" = "Show Installed";
        indexes_unreadable: template "fontsBrowse.indexesUnreadable" = "The font indexes can't be read: {error}";
        sources_failed: count "fontsBrowse.sourcesFailed" = "{n} font source couldn't be loaded" | "{n} font sources couldn't be loaded";
        source_error: template "fontsBrowse.sourceError" = "{source}: {error}";
        try_again: "fontsBrowse.tryAgain" = "Try Again";
        /// `{date}`: when the font list in use was issued.
        list_unreachable_dated: template "fontsBrowse.listUnreachableDated" = "Couldn't check for a newer font list. Showing the list from {date}.";
        list_unreachable: "fontsBrowse.listUnreachable" = "Couldn't check for a newer font list. Showing the built-in list.";
        list_not_verified: "fontsBrowse.listNotVerified" = "A newer font list failed its check, so it wasn't used.";
        list_rollback: "fontsBrowse.listRollback" = "The font list offered is older than the one in use, so it wasn't used.";
        list_needs_app: "fontsBrowse.listNeedsApp" = "A newer font list needs an app update.";
        list_incomplete: "fontsBrowse.listIncomplete" = "A newer font list couldn't be used in full, so the list in use stays.";
        loading: "fontsBrowse.loading" = "Loading fonts…";
        looking: "fontsBrowse.looking" = "Looking for installed fonts…";
        no_installed: "fontsBrowse.noInstalled" = "No installed fonts match";
        installed_empty: "fontsBrowse.installedEmpty" = "Fonts you install from Browse go here, for every Craft app.";
        try_name: "fontsBrowse.tryName" = "Try another name.";
        installing: "fontsBrowse.installing" = "Installing";
        removing: "fontsBrowse.removing" = "Removing";
        downloading: "fontsBrowse.downloading" = "Downloading";
        updating_system_fonts: "fontsBrowse.updatingSystemFonts" = "Updating system fonts";
        progress: template "fontsBrowse.progress" = "{what} {percent} %";
        /// `{size}`: the size of the whole download, with its unit.
        progress_of: template "fontsBrowse.progressOf" = "{what}, {percent}% of {size}";
        working: template "fontsBrowse.working" = "{what}…";
        retry: "fontsBrowse.retry" = "Retry";
        retry_family: template "fontsBrowse.retryFamily" = "Try {family} again";
        failed_install: "fontsBrowse.failedInstall" = "Couldn't install";
        failed_remove: "fontsBrowse.failedRemove" = "Couldn't remove";
        failed_download: "fontsBrowse.failedDownload" = "Couldn't download";
        failed_system_fonts: "fontsBrowse.failedSystemFonts" = "Couldn't update system fonts";
        /// `{what}`: one of the "Couldn't …" texts; `{error}`: why.
        failed_because: template "fontsBrowse.failedBecause" = "{what}: {error}";
        install: "fontsBrowse.install" = "Install";
        install_family: template "fontsBrowse.installFamily" = "Install {family}";
        answer_first: "fontsBrowse.answerFirst" = "Answer the question about downloads first.";
        install_all_apps: "fontsBrowse.installAllApps" = "Install for All Apps";
        install_craft_apps: "fontsBrowse.installCraftApps" = "Install for Craft Apps Only";
        more_options: template "fontsBrowse.moreOptions" = "More options for {family}";
        show_details: "fontsBrowse.showDetails" = "Show Details";
        preview: "fontsBrowse.preview" = "Preview";
        apply: "fontsBrowse.apply" = "Apply";
        apply_family: template "fontsBrowse.applyFamily" = "Apply {family}";
        cancel: "fontsBrowse.cancel" = "Cancel";
        cancel_family: template "fontsBrowse.cancelFamily" = "Cancel the download of {family}";
        /// Opens a question before anything is removed.
        remove_asks: "fontsBrowse.removeAsks" = "Remove…";
        variable: "fontsBrowse.variable" = "Variable";
        not_curated: "fontsBrowse.notCurated" = "Not curated";
        not_curated_tip: "fontsBrowse.notCuratedTip" = "This family comes from a source you added. Craft doesn't review it.";
        installed_from: template "fontsBrowse.installedFrom" = "Installed from {source}";
        installed_from_tip: template "fontsBrowse.installedFromTip" = "The {source} family of this name is installed. Install offers to replace it.";
        same_name_installed: "fontsBrowse.sameNameInstalled" = "Same name installed";
        same_name_tip: "fontsBrowse.sameNameTip" = "A font installed outside the font store has this name. Remove it with your system's font tools to install this one.";
        card_sample: "fontsBrowse.cardSample" = "Sample";
    }
}

/// The tabs in display order.
struct Tabs;

const TABS: [Tab; 2] = [Tab::Catalogue, Tab::Installed];

impl DisplayOrder<Tab> for Tabs {
    fn len(&self) -> usize {
        TABS.len()
    }

    fn key(&self, at: usize) -> Tab {
        TABS[at]
    }
}

impl ItemSource<Tab> for Tabs {}

/// The words and number formats a pass builds cards from.
pub(crate) struct Texts<'a> {
    pub panel: &'a FontsPanelWords,
    pub browse: &'a FontsBrowseWords,
    pub format: &'a Format,
    pub units: &'a Units,
}

impl Texts<'_> {
    fn styles(&self, n: usize) -> String {
        self.panel.styles.text(n as u64, &self.format.integer(n as u64))
    }

    fn families(&self, n: usize) -> String {
        self.panel.families.text(n as u64, &self.format.integer(n as u64))
    }

    /// The size of the job's download, once it is known.
    fn total(&self, job: &Running) -> Option<String> {
        (matches!(job.kind, Kind::Install | Kind::Preview) && job.progress.total > 0).then(|| self.units.file_size(job.progress.total))
    }
}

/// The question about downloads, as its card shows it.
pub(crate) struct ConsentQuestion {
    pub title: Label,
    pub text: Label,
    pub not_now: Label,
    pub allow: Label,
}

/// An action of a card's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardAction {
    Details,
    Preview,
    Install(bool),
    Remove,
}

impl FontsPanel {
    /// The panel's tabs: in a row of their own in a `column`, else beside the toolbar and as tall as it.
    pub(crate) fn tabs(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, format: &Format, column: bool) {
        // Neither list has a count until it is read.
        let counts = [self.catalogue.as_ref().ok().map(|c| c.index.families().len()), self.catalog.is_ready().then_some(self.installed.len())];
        if let Some(tab) = tab_row(ui, browse, format, self.tab, counts, column) {
            self.set_tab(tab);
        }
    }

    /// The search field and the sample controls over the list; without a filter pane (`column`) the Filters button too.
    pub(crate) fn toolbar(&mut self, ui: &mut Ui, texts: &Texts<'_>, search: Id, column: bool) {
        let browse = texts.browse;
        Stack::new().fill_width().pad(Pad::Regular).show(ui, |ui, _| {
            if !column && ui.available_width() >= INLINE_SAMPLE {
                self.sample_open = false;
                Grid::new(&INLINE_TOOLBAR).fill_width().show(ui, |ui, _| {
                    // Three fields share the row, so the hints are the short ones: the tab names the list, and the cards
                    // show the sample.
                    self.search_field(ui, browse, search, &browse.search_catalogue);
                    self.sample_field(ui, browse, &browse.sample_text, Some(&browse.sample_text));
                    self.size_field(ui, browse);
                });
                return;
            }
            let hint = match self.tab {
                Tab::Catalogue => &browse.search_catalogue,
                Tab::Installed => &browse.search_installed,
            };
            Row::new().fill_width().show(ui, |ui, _| {
                let field = self.search_field(ui, browse, search, hint);
                let filters = column.then(|| {
                    let on = self.filters_on();
                    let tip = (on > 0).then(|| Label::from(browse.filters_on.text(on as u64, &texts.format.integer(on as u64))));
                    let out = FiltersButton::new(browse.filters.clone(), tip, self.filters_open).id_salt("filters").show(ui);
                    if out.pressed {
                        self.filters_open = !self.filters_open;
                    }
                    out.response
                });
                let sample = IconButton::new(IconId::new("text"))
                    .label(browse.sample_text.clone())
                    .tooltip(browse.sample_text.clone())
                    .popup(PopupKind::Dialog)
                    .expanded(self.sample_open)
                    .id_salt("sample-text")
                    .show(ui);
                if clicked(&sample.response) {
                    self.sample_open = !self.sample_open;
                }
                let row = field.rect.union(sample.response.rect);
                if let Some(filters) = filters {
                    let mut open = self.filters_open;
                    popover(ui, browse.filters.clone(), &mut open, &filters, row).show(ui, |ui, _| self.filters_popover(ui, texts));
                    self.filters_open = open;
                }
                let mut open = self.sample_open;
                popover(ui, browse.sample_text.clone(), &mut open, &sample.response, row).show(ui, |ui, _| self.sample_popover(ui, browse));
                self.sample_open = open;
            });
        });
    }

    /// The tab's search field, with `hint` while it is empty. Down in it goes to the list.
    fn search_field(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, search: Id, hint: &Label) -> Response {
        let list = self.list_id(search);
        let text = match self.tab {
            Tab::Catalogue => &mut self.query.text,
            Tab::Installed => &mut self.installed_text,
        };
        let field = TextField::search(browse.search.clone(), Bind::bound(text)).placeholder(hint.clone()).sizing(Sizing::FillWidth);
        let out = field.up_down_reports().id(search).show(ui);
        if out.up_down == Some(false) {
            focus::request(ui.ctx(), FocusTarget::Id(list));
        }
        out.response
    }

    /// The id of the current tab's list. The catalogue's is another one for each index, as the cards' positions change.
    pub(crate) fn list_id(&self, search: Id) -> Id {
        match self.tab {
            Tab::Catalogue => search.with(("catalogue-cards", self.index_generation)),
            Tab::Installed => search.with("installed-cards"),
        }
    }

    /// The filter pane beside the list.
    pub(crate) fn filters(&mut self, ui: &mut Ui, texts: &Texts<'_>) {
        filter_pane(texts.browse).show(ui, |ui, _| {
            let browse = texts.browse;
            match self.tab {
                Tab::Catalogue if self.catalogue.is_ok() => {
                    let rows: Vec<_> = self.categories(texts, &browse.all_categories);
                    choice_list(ui, browse.category.clone(), texts.format, &mut self.query.category, &rows);
                    self.catalogue_filters(ui, texts, false);
                }
                // The font list can't be read, so there is nothing to filter.
                Tab::Catalogue => {
                    let idle = Stack::new().fill_width().gap(Gap::Section).id_salt("idle").enabled(false);
                    idle.show(ui, |ui, _| idle_filters(ui, texts.panel, browse, texts.format));
                }
                Tab::Installed => {
                    let rows = self.origins(texts);
                    choice_list(ui, browse.source.clone(), texts.format, &mut self.origin, &rows);
                    if self.selected_text.is_none() {
                        FieldGroup::new(browse.sample_text.clone()).show(ui, |ui, _| self.preset_field(ui, browse));
                    }
                    Text::new(browse.installed_note.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                }
            }
            self.settings_switches(ui, browse);
        });
    }

    /// What the Filters button opens: the filters, and how many families they leave.
    fn filters_popover(&mut self, ui: &mut Ui, texts: &Texts<'_>) {
        Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
            let browse = texts.browse;
            match self.tab {
                Tab::Catalogue => {
                    if self.catalogue.is_ok() {
                        self.catalogue_filters(ui, texts, true);
                    }
                }
                Tab::Installed => {
                    let entries: Vec<_> = self.origins(texts).into_iter().map(|(origin, name, _)| Entry::new(origin, name)).collect();
                    Stack::new().fill_width().show(ui, |ui, _| {
                        FieldGroup::new(browse.filters.clone()).show(ui, |ui, _| choice_field(ui, &browse.source, &mut self.origin, &entries, false));
                        Text::new(browse.installed_note.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    });
                }
            }
            self.settings_switches(ui, browse);
            Divider::horizontal().show(ui);
            let shown = match self.tab {
                Tab::Catalogue => self.results.len(),
                Tab::Installed => self.installed_shown_len(),
            };
            Row::new().fill_width().show(ui, |ui, _| {
                Text::new(Label::from(texts.families(shown))).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                if clicked(&Button::new(browse.clear_filters.clone()).enabled(self.filters_on() > 0).show(ui).response) {
                    self.clear_filters();
                }
            });
        });
    }

    /// The categories of the filter, each with its families under the other filters.
    fn categories(&self, texts: &Texts<'_>, all: &Label) -> Vec<(Option<Category>, Label, Option<usize>)> {
        let mut rows = vec![(None, all.clone(), Some(self.category_counts[0]))];
        rows.extend(
            Category::ALL
                .iter()
                .enumerate()
                .map(|(n, c)| (Some(*c), texts.panel.category(*c).clone(), Some(self.category_counts.get(n + 1).copied().unwrap_or(0)))),
        );
        rows
    }

    /// Where installed families come from, each with its families.
    fn origins(&self, texts: &Texts<'_>) -> [(Origin, Label, Option<usize>); 3] {
        let store = self.installed.iter().filter(|f| f.source == Source::Store).count();
        [
            (Origin::All, texts.browse.all_sources.clone(), Some(self.installed.len())),
            (Origin::Store, texts.panel.font_store.clone(), Some(store)),
            (Origin::System, texts.panel.system.clone(), Some(self.installed.len() - store)),
        ]
    }

    /// The catalogue's filters as one form. In the popover (`category`) it has the category too, which the pane lists
    /// above the form; the pane has the sample's preset, which the Sample Text popover has in a column.
    fn catalogue_filters(&mut self, ui: &mut Ui, texts: &Texts<'_>, category: bool) {
        let browse = texts.browse;
        let Ok(c) = &self.catalogue else { return };
        let index = Arc::clone(&c.index);
        let (languages, scripts) = (c.search.languages().to_vec(), c.search.scripts().to_vec());
        FieldGroup::new(browse.filters.clone()).gap(Gap::Stack).show(ui, |ui, _| {
            if category {
                let entries: Vec<_> =
                    self.categories(texts, &browse.all_categories).into_iter().map(|(category, name, _)| Entry::new(category, name)).collect();
                choice_field(ui, &browse.category, &mut self.query.category, &entries, false);
            }
            let mut entries = vec![Entry::new(None, browse.any_script.clone())];
            entries.extend(scripts.iter().filter_map(|&i| index.scripts().get(i)).map(|s| Entry::new(Some(s.id.clone()), s.name.clone())));
            choice_field(ui, &browse.script, &mut self.query.script, &entries, false);

            let mut entries = vec![Entry::new(None, browse.any_language.clone())];
            entries.extend(languages.iter().filter_map(|&i| {
                let l = index.languages().get(i)?;
                let label = match l.autonym.as_deref() {
                    Some(autonym) if autonym != l.name => format!("{} · {autonym}", l.name),
                    _ => l.name.clone(),
                };
                Some(Entry::new(Some(i), label))
            }));
            choice_field(ui, &browse.language, &mut self.query.language, &entries, true);

            if index.sources().len() > 1 {
                let mut entries = vec![Entry::new(None, browse.all_sources.clone())];
                entries.extend(index.sources().iter().map(|s| Entry::new(Some(s.id.clone()), s.name.clone())));
                choice_field(ui, &browse.source, &mut self.source, &entries, false);
            }
            if !category && self.selected_text.is_none() {
                self.preset_field(ui, browse);
            }
        });
        let mut hide = self.show == ShowFilter::NotInstalled;
        let before = hide;
        Checkbox::new(Bind::bound(&mut hide)).label(browse.hide_installed.clone()).show(ui);
        if hide != before {
            self.show = if hide { ShowFilter::NotInstalled } else { ShowFilter::All };
        }
    }

    /// The download and system font switches, unless the host has them in a menu of its own.
    fn settings_switches(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        if self.settings_in_menu {
            return;
        }
        if self.downloads_switch {
            let mut allowed = self.allowed();
            let before = allowed;
            Checkbox::new(Bind::bound(&mut allowed)).label(browse.allow_font_downloads.clone()).tooltip(browse.downloads_hint.clone()).show(ui);
            if allowed != before && !self.refuses_injected(true) {
                let _ = self.set_downloads_allowed(allowed);
            }
        }
        if self.installer.available_to_all_supported() {
            let mut on = self.craft_apps_only;
            Checkbox::new(Bind::bound(&mut on)).label(browse.craft_apps_only.clone()).tooltip(browse.craft_apps_only_hint.clone()).show(ui);
            if on != self.craft_apps_only {
                self.set_craft_apps_only(on);
            }
        }
    }

    /// How many of the current tab's filters are on.
    pub(crate) fn filters_on(&self) -> usize {
        match self.tab {
            Tab::Catalogue => [
                self.query.category.is_some(),
                self.query.language.is_some(),
                self.query.script.is_some(),
                self.source.is_some(),
                self.show != ShowFilter::All,
            ]
            .into_iter()
            .filter(|on| *on)
            .count(),
            Tab::Installed => usize::from(self.origin != Origin::All),
        }
    }

    /// Turns the current tab's filters off.
    fn clear_filters(&mut self) {
        match self.tab {
            Tab::Catalogue => {
                self.query.category = None;
                self.query.language = None;
                self.query.script = None;
                self.source = None;
                self.show = ShowFilter::All;
            }
            Tab::Installed => self.origin = Origin::All,
        }
    }

    /// What the Sample Text button opens.
    fn sample_popover(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
            FieldGroup::new(browse.sample_text.clone()).gap(Gap::Stack).show(ui, |ui, _| {
                Field::new(browse.text.clone()).show(ui, |ui, _| self.sample_field(ui, browse, &browse.text, None));
                Field::new(browse.size.clone()).show(ui, |ui, _| self.size_field(ui, browse));
            });
            Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                for (preset, name) in presets(browse) {
                    let button = Button::new(name).enabled(self.selected_text.is_none());
                    if clicked(&button.show(ui).response) {
                        self.set_preset(preset);
                    }
                }
            });
        });
    }

    /// The presets in the filter pane, for the sample field that shows in the toolbar.
    fn preset_field(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        let current = self.settings.sample.trim().is_empty().then_some(self.settings.preset);
        let mut chosen = current;
        let entries = presets(browse).map(|(preset, name)| Entry::new(Some(preset), name));
        Field::new(browse.card_sample.clone()).show(ui, |ui, _| {
            Select::new(browse.card_sample.clone(), Bind::bound(&mut chosen), &entries)
                .placeholder(browse.your_text.clone())
                .sizing(Sizing::FillWidth)
                .show(ui);
        });
        if let Some(preset) = chosen.filter(|_| chosen != current) {
            self.set_preset(preset);
        }
    }

    /// Shows the text of `preset`, in place of a typed one.
    fn set_preset(&mut self, preset: Preset) {
        self.settings.preset = preset;
        self.settings.sample.clear();
    }

    /// The user's sample text, with `hint` while there is none, or the sample the cards show then; read only, with the
    /// host's selected text, while there is one.
    fn sample_field(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, label: &Label, hint: Option<&Label>) {
        if let Some(text) = &self.selected_text {
            let field = TextField::new(browse.selected_text.clone(), Bind::given(text.clone())).id_salt("selected-text");
            field.read_only(true).sizing(Sizing::FillWidth).show(ui);
            return;
        }
        let hint = hint.cloned().unwrap_or_else(|| {
            let index = self.index();
            let latin = index.as_ref().and_then(|index| index.sample("Latn")).map(|sample| sample.text.as_str());
            Label::from(self.sample_for(latin, ["Latn"]))
        });
        TextField::new(label.clone(), Bind::bound(&mut self.settings.sample)).placeholder(hint).sizing(Sizing::FillWidth).show(ui);
    }

    /// The sample's size.
    fn size_field(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        let before = f64::from(self.points());
        let mut size = before;
        size_slider(ui, browse, &mut size);
        if size != before {
            self.settings.size = size as f32;
            self.settings.auto_size = false;
        }
    }

    /// Shows what narrows the list, the message row and the cards, with the question about downloads under them.
    /// Returns the range of visible catalogue cards, if any.
    pub(crate) fn main(
        &mut self,
        ui: &mut Ui,
        texts: &Texts<'_>,
        folder: &Folder,
        host: Option<&Arc<Host>>,
        search: Id,
        question: Option<&ConsentQuestion>,
    ) -> Option<Range<usize>> {
        let mut answer = None;
        let focuses = self.focus_consent;
        let main = Stack::new().fill().gap(Gap::None);
        let shown = match question {
            Some(question) => main
                .footer(|ui, _| {
                    if let Some(given) = consent_card(ui, question, focuses) {
                        answer = Some(given);
                    }
                })
                .footer_rule()
                .show(ui, |ui, _| self.list_and_notes(ui, texts, folder, host, search)),
            None => main.show(ui, |ui, _| self.list_and_notes(ui, texts, folder, host, search)),
        };
        if answer.is_some() {
            self.consent_answer = answer;
        }
        shown.inner.flatten()
    }

    fn list_and_notes(&mut self, ui: &mut Ui, texts: &Texts<'_>, folder: &Folder, host: Option<&Arc<Host>>, search: Id) -> Option<Range<usize>> {
        let typed = &self.settings.sample;
        self.subsets.typed(format!("{:?}\n{:?}\n{typed}", self.settings.preset, self.query.language));
        self.problem_notice(ui, texts.panel);
        match self.tab {
            Tab::Catalogue => self.catalogue_list(ui, texts, host, search),
            Tab::Installed => {
                self.installed_list(ui, texts, folder, host, search);
                None
            }
        }
    }

    /// The last problem, above the list. An open details dialog shows it instead.
    fn problem_notice(&self, ui: &mut Ui, words: &FontsPanelWords) {
        if self.detail.is_some() && !self.pane {
            return;
        }
        let problems: Vec<_> = self.notice_labels(ui, words, None).into_iter().flatten().collect();
        if problems.is_empty() {
            return;
        }
        Stack::new().fill_width().pad(Pad::Regular).show(ui, |ui, _| {
            for (salt, label) in &problems {
                Notice::new(Tone::Bad, label.clone()).id_salt(salt).announce(Politeness::Assertive).show(ui);
            }
        });
        Divider::horizontal().show(ui);
    }

    /// How many families the search and filters leave, with a way to clear the filters. Nothing while neither is on.
    fn count_line(&mut self, ui: &mut Ui, texts: &Texts<'_>, shown: usize, total: usize) {
        let (filters, search) = (self.filters_on() > 0, !self.search_text().trim().is_empty());
        if !filters && !search {
            return;
        }
        // The message in an empty list's place has the button that clears them.
        let clears = filters && shown > 0;
        let count = texts.browse.narrowed.fill(&[("shown", &texts.format.integer(shown as u64)), ("total", &texts.format.integer(total as u64))]);
        padded_line(ui, |ui| {
            Text::new(Label::from(count.clone())).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
            if clears && clicked(&Link::new(texts.browse.clear_filters.clone()).show(ui)) {
                self.clear_filters();
            }
        });
        Divider::horizontal().show(ui);
    }

    fn search_text(&self) -> &str {
        match self.tab {
            Tab::Catalogue => &self.query.text,
            Tab::Installed => &self.installed_text,
        }
    }

    /// The font list can't be fetched and the preview service doesn't answer: this computer has no connection.
    fn offline(&self) -> bool {
        self.subsets.unreachable().is_some()
            && self.catalogue.as_ref().is_ok_and(|c| c.index.problems().iter().any(|problem| problem.kind == ProblemKind::Unreachable))
    }

    /// One message over the catalogue: that this computer is offline, where that explains every problem, else what is
    /// wrong with the font sources and the preview server, else that downloads are off.
    fn message_row(&mut self, ui: &mut Ui, texts: &Texts<'_>, index: &Index, host: Option<&Arc<Host>>) {
        let browse = texts.browse;
        let down = self.subsets.unreachable().map(|(server, error)| (server.to_owned(), error.to_owned()));
        let problems = !index.problems().is_empty();
        if down.is_none() && !problems && (self.allowed() || self.settings.hide_download_note) {
            return;
        }
        let offline = self.offline();
        let down = down.map(|(server, error)| Label::from(browse.previews_unreachable.fill(&[("server", &server), ("error", &error)])));
        Stack::new().fill_width().pad(Pad::Regular).show(ui, |ui, _| {
            // The offline line stands for a font list that can't be fetched, not for the other problems.
            if problems && !(offline && index.problems().iter().all(|problem| problem.kind == ProblemKind::Unreachable)) {
                self.source_problems(ui, texts, index, host, down.clone());
            } else if let Some(unreachable) = &down {
                let (title, text) =
                    if offline { (&browse.offline, browse.offline_text.clone()) } else { (&browse.previews_unavailable, unreachable.clone()) };
                let notice = Notice::new(Tone::Warn, text)
                    .id_salt("previews")
                    .title(title.clone())
                    .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new("offline"))))
                    .action(NoticeAction::new(browse.try_again.clone()))
                    .announce(Politeness::Polite);
                if calm(notice, offline).show(ui).action == Some(0) {
                    self.subsets.retry();
                    if self.allowed() && problems {
                        self.fetch_sources(host);
                    }
                }
            } else {
                self.download_note(ui, browse);
            }
        });
        Divider::horizontal().show(ui);
    }

    fn download_note(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        // With a preview service, samples show without asking: the note is about installs only.
        let text = if self.subsets.available() { &browse.installs_off_text } else { &browse.downloads_off_text };
        let out = Notice::new(Tone::Info, text.clone())
            .title(browse.downloads_off.clone())
            .action(NoticeAction::new(browse.allow_downloads.clone()))
            .dismiss()
            .show(ui);
        if out.action == Some(0) && !self.refuses_injected(true) {
            let _ = self.set_downloads_allowed(true);
        }
        if out.dismissed {
            self.settings.hide_download_note = true;
        }
    }

    /// What is wrong with the font list or with sources that couldn't be loaded, in one notice; the other sources show
    /// as usual. `previews` is the line about a preview server that doesn't answer.
    fn source_problems(&mut self, ui: &mut Ui, texts: &Texts<'_>, index: &Index, host: Option<&Arc<Host>>, previews: Option<Label>) {
        let browse = texts.browse;
        let (list, sources): (Vec<_>, Vec<_>) = index.problems().iter().partition(|p| p.kind != ProblemKind::Source);
        let only_unreachable = sources.is_empty() && list.iter().all(|p| p.kind == ProblemKind::Unreachable);
        let mut lines: Vec<Label> = list
            .iter()
            .map(|problem| problem_text(browse, index, problem))
            .chain(sources.iter().take(SOURCE_NOTICES).map(|problem| problem_text(browse, index, problem)))
            .collect();
        let retries = previews.is_some();
        lines.extend(previews);
        if lines.is_empty() {
            return;
        }
        // Offline, every Install waits and the samples are missing: the notice says that first, and tells the change.
        let offline = self.offline();
        let first = if offline { browse.offline_text.clone() } else { lines.remove(0) };
        let mut notice = Notice::new(if only_unreachable { Tone::Info } else { Tone::Warn }, first)
            .id_salt("source-problems")
            .lines(lines)
            .announce(Politeness::Polite);
        if offline {
            notice = notice.title(browse.offline.clone());
        } else if !sources.is_empty() {
            notice = notice.title(Label::from(browse.sources_failed.text(sources.len() as u64, &texts.format.integer(sources.len() as u64))));
        }
        let fetches = self.allowed() && !self.fetching_sources();
        if fetches || retries {
            notice = notice.action(NoticeAction::new(browse.try_again.clone()));
        }
        if calm(notice, offline).show(ui).action == Some(0) {
            if retries {
                self.subsets.retry();
            }
            if fetches {
                self.fetch_sources(host);
            }
        }
    }

    fn catalogue_list(&mut self, ui: &mut Ui, texts: &Texts<'_>, host: Option<&Arc<Host>>, search: Id) -> Option<Range<usize>> {
        let index = match &self.catalogue {
            Ok(c) => Arc::clone(&c.index),
            Err(error) => {
                let error = Label::from(texts.browse.indexes_unreadable.fill(&[("error", error.as_str())]));
                self.damaged_list(ui, texts.browse, error, host);
                return None;
            }
        };
        self.message_row(ui, texts, &index, host);
        self.count_line(ui, texts, self.results.len(), index.families().len());
        if self.results.is_empty() {
            self.no_match(ui, texts.browse);
            return None;
        }
        let results = self.results.clone();
        let shown = {
            let me = &*self;
            let keys = CardKeys::new(&results, CardKey::Index, |i| index.families().get(i).map(|f| f.family.as_str()));
            FamilyCards::new(texts.browse.cards.clone()).selected_key(me.selected_card().cloned()).id(me.list_id(search)).show_items(
                ui,
                &keys,
                &mut |key, _| {
                    FamilyCard::new(match key {
                        CardKey::Index(i) => me.catalogue_card(&index, *i, texts),
                        CardKey::Installed(..) => CardData::empty(),
                    })
                },
            )
        };
        self.card_menu(ui, texts, host, &shown);
        self.take_card_events(host, shown.events);
        Some(shown.visible)
    }

    /// What the cards of either tab reported.
    fn take_card_events(&mut self, host: Option<&Arc<Host>>, events: Vec<CollectionEvent<CardKey, CardEvent>>) {
        for event in events {
            match event {
                CollectionEvent::Selection { change, .. } => {
                    let mut selection = self.selected_card().cloned().map_or_else(Selection::default, Selection::single);
                    craft_behavior::SelectionModel::apply(&mut selection, change);
                    let chosen = selection.lead;
                    self.select_card(chosen);
                }
                CollectionEvent::Activate(key) => self.show_details(&key),
                CollectionEvent::Item(CardKey::Index(i), CardEvent::Install(share)) => self.ask(host, Pending::Install(i, share)),
                CollectionEvent::Item(_, CardEvent::Cancel(id)) => self.jobs.cancel(id),
                CollectionEvent::Item(key, CardEvent::Apply) => self.applied = regular(&self.faces_of(&key)).cloned(),
                CollectionEvent::Item(CardKey::Index(i), CardEvent::Retry) => {
                    let failed = self.index().and_then(|index| {
                        let family = index.families().get(i)?;
                        self.failed.get(&family_key(&family.source, &family.family))?.retry.clone()
                    });
                    if let Some(retry) = failed {
                        self.retry(host, retry);
                    }
                }
                _ => {}
            }
        }
    }

    /// The installed faces of a card's family.
    fn faces_of(&self, key: &CardKey) -> Vec<crate::FaceInfo> {
        match key {
            CardKey::Index(i) => {
                let family = self.index().and_then(|index| index.families().get(*i).cloned());
                family.map_or_else(Vec::new, |f| self.installs.faces(&f.source, &f.family))
            }
            CardKey::Installed(..) => self.installed_family(key).map_or_else(Vec::new, |family| family.faces.clone()),
        }
    }

    /// The selected card of the current tab.
    pub(crate) fn selected_card(&self) -> Option<&CardKey> {
        self.selected[self.tab.slot()].as_ref()
    }

    /// Selects a card of the current tab. Beside the list, the details follow it.
    fn select_card(&mut self, key: Option<CardKey>) {
        if self.pane {
            self.detail = None;
            if let Some(detail) = key.as_ref().and_then(|key| self.detail_of(key)) {
                self.open_detail(detail);
            }
        }
        self.remember_card(key);
    }

    fn remember_card(&mut self, key: Option<CardKey>) {
        let slot = self.tab.slot();
        self.selected[slot] = key;
        self.selected_injected[slot] = self.injected;
    }

    /// Shows the details of a card's family, beside the list or in a dialog.
    fn show_details(&mut self, key: &CardKey) {
        self.remember_card(Some(key.clone()));
        if let Some(detail) = self.detail_of(key) {
            self.open_detail(detail);
        }
    }

    /// The details of a card's family: the catalogue's for an installed store family it holds.
    pub(crate) fn detail_of(&self, key: &CardKey) -> Option<Detail> {
        if let CardKey::Index(i) = key {
            return Some(Detail::Family(*i));
        }
        let family = self.installed_family(key)?;
        // Use the recorded owner when known. Older stores can only match by the displayed name.
        let owner = family.faces.iter().find_map(|f| self.installs.owner(f));
        let in_index = self.index().and_then(|index| {
            index.families().iter().position(|f| match &owner {
                Some(key) => f.source == key.source && same_family_name(&f.family, &key.family),
                None => same_family_name(&f.family, &family.name),
            })
        });
        Some(match in_index {
            Some(i) if family.source == Source::Store => Detail::Family(i),
            _ => Detail::Installed(family.name.clone(), family.source),
        })
    }

    /// The menu of the card that asks for one: its More button, a secondary click or the Menu key.
    fn card_menu(&mut self, ui: &mut Ui, texts: &Texts<'_>, host: Option<&Arc<Host>>, shown: &CollectionResponse<CardKey, CardEvent>) {
        let Some(key) = shown.menu.as_ref().map(|request| request.key.clone()) else { return };
        let card = match (&key, self.index()) {
            (CardKey::Index(i), Some(index)) => self.catalogue_card(&index, *i, texts),
            (CardKey::Index(_), None) => return,
            (CardKey::Installed(..), _) => self.installed_card(&key, texts),
        };
        let browse = texts.browse;
        let mut entries = vec![Entry::new(CardAction::Details, browse.show_details.clone())];
        match &card.state {
            CardState::Offer { preview, destinations, .. } if card.held.is_none() => {
                if *preview {
                    entries.push(Entry::new(CardAction::Preview, browse.preview.clone()));
                }
                if *destinations {
                    entries.push(Entry::separator());
                    entries.push(Entry::new(CardAction::Install(true), browse.install_all_apps.clone()));
                    entries.push(Entry::new(CardAction::Install(false), browse.install_craft_apps.clone()));
                }
            }
            CardState::Removable => {
                entries.push(Entry::separator());
                entries.push(Entry::new(CardAction::Remove, browse.remove_asks.clone()));
            }
            _ => {}
        }
        let label = browse.more_options.fill(&[("family", card.name.as_str())]);
        let picked = Menu::context(Label::from(label), &shown.response).pick(ui, &entries).picked;
        if matches!(picked, Some(CardAction::Preview | CardAction::Install(_))) {
            // The menu closes, and the question about downloads gives the focus back to where it is now.
            focus::request(ui.ctx(), FocusTarget::Id(shown.response.id));
        }
        match (picked, &key) {
            (Some(CardAction::Details), _) => self.show_details(&key),
            (Some(CardAction::Preview), CardKey::Index(i)) => self.ask(host, Pending::Preview(*i)),
            (Some(CardAction::Install(share)), CardKey::Index(i)) => self.ask(host, Pending::Install(*i, Some(share))),
            (Some(CardAction::Remove), _) => {
                let faces = match (&key, self.index()) {
                    (CardKey::Index(i), Some(index)) => {
                        index.families().get(*i).map_or_else(Vec::new, |f| self.installs.store_faces(&f.source, &f.family))
                    }
                    _ => self.faces_of(&key),
                };
                self.removing = Some(Removing { family: card.name, faces, injected: self.injected });
            }
            _ => {}
        }
    }

    /// Asks the preview service for the subsets of the catalogue cards on screen, at the positions `visible` of the
    /// results, and round them; cancels what the list asked for when it shows no card.
    pub(crate) fn request_subsets(&mut self, visible: Option<Range<usize>>) {
        let Some((visible, index)) = visible.zip(self.index()) else {
            self.subsets.cancel_all();
            return;
        };
        let window = Subsets::window(&visible, self.results.len());
        let selected = self.selected_text.as_deref();
        let rows: Vec<Option<SubsetRow<'_>>> = window.clone().map(|n| self.subset_row(&index, *self.results.get(n)?, selected)).collect();
        self.subsets.request(&index, window.start, &rows, visible);
    }

    /// The family at `i` in the index as a row drawn with a subset: `None` when it is installed or previewed whole.
    fn subset_row<'a>(&self, index: &'a Index, i: usize, selected: Option<&'a str>) -> Option<SubsetRow<'a>> {
        let family = index.families().get(i)?;
        if self.installs.installed(&family.source, &family.family) || self.previewed.contains_key(&family_key(&family.source, &family.family)) {
            return None;
        }
        Some((family, self.family_sample(index, family), selected))
    }

    /// The typed sample or preset for a family of the index.
    pub(crate) fn family_sample(&self, index: &Index, family: &Family) -> String {
        self.sample_for(samples::of_family(index, family), family.scripts.iter().map(String::as_str))
    }

    /// The sample the installed family `name` shows: that of the index's family of the name, else the preset's.
    pub(crate) fn installed_sample(&self, name: &str) -> String {
        if let Some(text) = &self.selected_text {
            return text.clone();
        }
        let index = self.index();
        let family = index.as_deref().and_then(|index| Some((index, index.family(name)?)));
        family.map_or_else(|| self.sample_for(None, []), |(index, family)| self.family_sample(index, family))
    }

    fn installed_list(&mut self, ui: &mut Ui, texts: &Texts<'_>, folder: &Folder, host: Option<&Arc<Host>>, search: Id) {
        let browse = texts.browse;
        if !self.catalog.is_ready() {
            loading_cards(ui, &browse.looking, self.points());
            craft_ui::runtime::frame::request_repaint_after(ui.ctx(), SCAN_POLL_SECONDS);
            return;
        }
        let shown = self.installed_shown(folder);
        self.count_line(ui, texts, shown.len(), self.installed.len());
        if shown.is_empty() {
            self.no_match(ui, browse);
            return;
        }
        let out = {
            let me = &*self;
            let key = |i: usize| me.installed.get(i).map_or(CardKey::Index(i), |f| CardKey::Installed(f.name.to_lowercase(), f.source));
            let keys = CardKeys::new(&shown, key, |i| me.installed.get(i).map(|f| f.name.as_str()));
            FamilyCards::new(browse.cards.clone()).selected_key(me.selected_card().cloned()).id(me.list_id(search)).show_items(
                ui,
                &keys,
                &mut |key, _| FamilyCard::new(me.installed_card(key, texts)),
            )
        };
        self.card_menu(ui, texts, host, &out);
        self.take_card_events(host, out.events);
    }

    pub(crate) fn installed_family(&self, key: &CardKey) -> Option<&InstalledFamily> {
        let CardKey::Installed(name, source) = key else { return None };
        self.installed_named(name).iter().find(|family| family.source == *source)
    }

    /// The installed families of the lowercase `name`, one for each place it is installed in.
    fn installed_named(&self, name: &str) -> &[InstalledFamily] {
        // The families are in the order of their lowercase names.
        let start = self.installed.partition_point(|family| family.name.to_lowercase().as_str() < name);
        let end = start + self.installed[start..].partition_point(|family| family.name.to_lowercase() == name);
        &self.installed[start..end]
    }

    /// The empty list: what no font matches, and the way back. The first action undoes the narrowest cause.
    fn no_match(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        let filtered = self.filters_on() > 0;
        let typed = self.search_text().trim().to_owned();
        let title = match (typed.is_empty(), self.tab) {
            (false, _) => Label::from(browse.no_match_text.fill(&[("text", &typed)])),
            (true, Tab::Catalogue) => browse.no_match.clone(),
            (true, Tab::Installed) => browse.no_installed.clone(),
        };
        let store_only = self.tab == Tab::Installed && self.origin == Origin::Store && typed.is_empty();
        let hint = if store_only {
            browse.installed_empty.clone()
        } else if filtered {
            browse.filters_narrow.clone()
        } else {
            browse.try_name.clone()
        };
        let mut notice = Notice::new(Tone::Neutral, hint)
            .title(title)
            .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new("search"))))
            .layout(NoticeLayout::Centred)
            .sizing(Sizing::Fill)
            .announce(Politeness::Polite);
        if filtered {
            notice = notice.action(NoticeAction::new(browse.clear_filters.clone()).default_action());
        }
        if !typed.is_empty() {
            let clear = NoticeAction::new(browse.clear_search_text.clone());
            notice = notice.action(if filtered { clear } else { clear.default_action() });
        }
        match notice.show(ui).action {
            Some(0) if filtered => self.clear_filters(),
            Some(_) => match self.tab {
                Tab::Catalogue => self.query.text.clear(),
                Tab::Installed => self.installed_text.clear(),
            },
            None => {}
        }
    }

    /// The font list can't be read: `error` says why in the tooltip.
    fn damaged_list(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, error: Label, host: Option<&Arc<Host>>) {
        let out = Notice::new(Tone::Bad, browse.list_damaged_text.clone())
            .title(browse.list_damaged.clone())
            .layout(NoticeLayout::Centred)
            .sizing(Sizing::Fill)
            .tooltip(error.clone())
            .description(error.as_str())
            .action(NoticeAction::new(browse.try_again.clone()).default_action())
            .action(NoticeAction::new(browse.show_installed.clone()))
            .announce(Politeness::Assertive)
            .show(ui);
        match out.action {
            Some(0) => self.read_sources(host),
            Some(_) => self.set_tab(Tab::Installed),
            None => {}
        }
    }

    /// What a catalogue family's card shows.
    fn catalogue_card(&self, index: &Index, i: usize, texts: &Texts<'_>) -> CardData {
        let Some(family) = index.families().get(i) else { return CardData::empty() };
        let key = family_key(&family.source, &family.family);
        let faces = self.installs.faces(&family.source, &family.family);
        let installed = regular(&faces).cloned();
        let previewed = self.previewed.get(&key).and_then(|f| regular(f)).cloned();
        let row = self.subset_row(index, i, self.selected_text.as_deref());
        let drawn = row.as_ref().is_some_and(|row| self.subsets.draws(index, row));
        let job = self.jobs.related(&faces, |job| job.matches(&family.source, &family.family)).next();
        let cancel = job.filter(|job| job.can_cancel()).map(|job| job.id);
        let apply = installed.as_ref().is_some_and(|face| self.applies(face));
        let state = if let Some(job) = job {
            CardState::Running(job.kind_for(&faces), job.fraction())
        } else if let Some(failure) = self.removal_failure(&faces).or_else(|| self.failed.get(&key)) {
            CardState::Failed(failure.kind, failure.error.clone(), failure.retry.is_some())
        } else if self.installs.outside_only(&family.source, &family.family) {
            CardState::SameName
        } else if installed.is_some() {
            let removable = faces.iter().any(|face| face.source == Source::Store);
            if removable { CardState::Removable } else { CardState::Installed }
        } else {
            let installed_from = self
                .installs
                .others(&family.source, &family.family)
                .first()
                .map(|key| index.source(&key.source).map_or_else(|| key.source.clone(), |s| s.name.clone()));
            CardState::Offer {
                preview: !drawn && !self.previewed.contains_key(&key),
                destinations: self.installer.available_to_all_supported(),
                installed_from,
            }
        };
        let (source, curated) = source_label(index, family);
        let mut facts = vec![category_label(texts.panel, family), texts.styles(style_count(family))];
        if self.catalogue.as_ref().is_ok_and(|c| c.shared_names.contains(&family.family.to_lowercase())) {
            facts.insert(0, source.to_owned());
        }
        if family.files.iter().any(|file| !file.axes.is_empty()) {
            facts.push(texts.browse.variable.as_str().to_owned());
        }
        facts.retain(|fact| !fact.is_empty());
        let (face, selected) = match (installed, previewed) {
            (Some(face), _) => (Some(HeldFace::local(Owner::Installed, face, &self.catalog)), true),
            (None, Some(face)) => (Some(HeldFace::local(Owner::Preview, face, &self.previews)), true),
            (None, None) => row
                .as_ref()
                .and_then(|row| self.subsets.font(index, row))
                .map_or((None, false), |(font, selected)| (Some(HeldFace::Subset(font)), selected)),
        };
        let sample = self
            .selected_text
            .as_ref()
            .filter(|_| selected)
            .cloned()
            .or_else(|| row.map(|(_, ordinary, _)| ordinary))
            .unwrap_or_else(|| self.family_sample(index, family));
        // With downloads off, Install only asks about them. It stays enabled offline then, as Try Again can't read the
        // font list again.
        let held = if self.asking.is_some() {
            Some(texts.browse.answer_first.clone())
        } else {
            (self.offline() && self.allowed_as_read()).then(|| texts.browse.offline.clone())
        };
        CardData {
            name: family.family.clone(),
            meta: facts.join(" · "),
            sample,
            points: self.points(),
            curated,
            state,
            apply,
            cancel,
            marked: true,
            bare: face.is_none() && (!drawn || self.subsets.unreachable().is_some()),
            held,
            // The family the question is about keeps its main button, faded, while the question waits.
            primary: self.asking.as_ref().is_none_or(|(pending, _)| pending.family() == i),
            beside: self.pane,
            total: job.and_then(|job| texts.total(job)),
            face,
        }
    }

    /// What an installed family's card shows.
    fn installed_card(&self, key: &CardKey, texts: &Texts<'_>) -> CardData {
        let Some(family) = self.installed_family(key) else { return CardData::empty() };
        // The category comes from the catalogue; a family it doesn't have shows where it is from, and so do two of one
        // name.
        let index = self.index();
        let namesakes = self.installed_named(&family.name.to_lowercase()).len() > 1;
        let kind = index
            .as_deref()
            .filter(|_| !namesakes)
            .and_then(|index| index.family(&family.name))
            .map(|known| category_label(texts.panel, known))
            .filter(|category| !category.is_empty())
            .unwrap_or_else(|| source_name(texts.panel, family.source).as_str().to_owned());
        let job = self.jobs.related(&family.faces, |job| self.installs.installed_job(family, job)).next();
        let state = match job {
            Some(job) => CardState::Running(job.kind_for(&family.faces), job.fraction()),
            None => match self.removal_failure(&family.faces) {
                Some(failure) => CardState::Failed(failure.kind, failure.error.clone(), false),
                None if family.removable() => CardState::Removable,
                None => CardState::System,
            },
        };
        CardData {
            name: family.name.clone(),
            meta: [kind, texts.styles(family.faces.len())].join(" · "),
            sample: self.installed_sample(&family.name),
            points: self.points(),
            curated: true,
            state,
            apply: regular(&family.faces).is_some_and(|face| self.applies(face)),
            cancel: job.filter(|job| job.can_cancel()).map(|job| job.id),
            marked: false,
            bare: false,
            held: None,
            primary: self.asking.is_none(),
            beside: self.pane,
            total: job.and_then(|job| texts.total(job)),
            face: regular(&family.faces).cloned().map(|face| HeldFace::local(Owner::Installed, face, &self.catalog)),
        }
    }
}

/// `notice` as a message that is no fault of the fonts, where it is about being `offline`: only its icon is in the
/// warning color, and its action is a button at the end of the row.
fn calm(notice: Notice<'_>, offline: bool) -> Notice<'_> {
    if offline { notice.plain_title().button_actions() } else { notice }
}

/// The presets in display order, with their names.
fn presets(browse: &FontsBrowseWords) -> [(Preset, Label); 3] {
    [(Preset::Sentence, browse.sentence.clone()), (Preset::Alphabet, browse.alphabet.clone()), (Preset::Numerals, browse.numerals.clone())]
}

/// A popover under the toolbar's `row`, ending where the row ends and as wide as its content but no wider than the row,
/// that `opener` opens.
fn popover<'a>(ui: &Ui, label: Label, open: &'a mut bool, opener: &Response, row: Rect) -> Popover<'a> {
    let tokens = &Env::of(ui).tokens;
    let most = tokens.size.popover_max.min(row.width());
    // The popover's edge stands clear of the row's fields.
    let row = Anchor::Rect(row.expand2(Vec2::new(0.0, tokens.space.gap.inline)));
    let under_row = Place::anchored(row.clone(), Side::Below, Align::End);
    Popover::new(label, Bind::bound(open))
        .max_width(LeastWidth::Points(most as u16))
        .opened_by(opener)
        .overlay(|overlay| overlay.place(under_row).opener_anchor(row).min_width(MinWidth::None))
}

/// The tabs with their `counts`, `shown` marked; returns the tab that was picked.
fn tab_row(ui: &mut Ui, browse: &FontsBrowseWords, format: &Format, shown: Tab, counts: [Option<usize>; 2], column: bool) -> Option<Tab> {
    let height = |overrides: &mut Overrides| {
        overrides.values.set(if column { TextTabHeight::Row } else { TextTabHeight::Toolbar });
    };
    let mut picked = None;
    with_env(ui, height, |ui| {
        let kind = Env::of(ui).get::<DialogTabLook>().kind();
        Stack::new().fill_width().pad(Pad::Regular).pad_edges(PadEdges::Inline).id_salt("tabs").show(ui, |ui, _| {
            let out = TabStrip::new(browse.tabs.clone()).kind(kind).shown(shown).show_items(ui, &Tabs, &mut |tab, _| {
                let (label, count) = match tab {
                    Tab::Catalogue => (&browse.tab_browse, counts[0]),
                    Tab::Installed => (&browse.tab_installed, counts[1]),
                };
                let item = TabItem::new(label.clone());
                match count {
                    Some(count) => item.detail(Label::from(format.integer(count as u64))),
                    None => item,
                }
            });
            for event in out.response.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event {
                    picked = keys.into_iter().last().or(picked);
                }
            }
        });
        if column {
            Divider::horizontal().show(ui);
        }
    });
    picked
}

/// The slider and field of the sample's `size`, across the room they are given.
fn size_slider(ui: &mut Ui, browse: &FontsBrowseWords, size: &mut f64) {
    let field = SliderField::new(browse.size.clone(), Bind::bound(size), SAMPLE_POINTS).unit_kind(UnitKind::Points).layout(SliderFieldLayout::Inline);
    field.field_sizing(Sizing::Content).show(ui);
}

/// The pane at the list's reading start, for the filters.
fn filter_pane(browse: &FontsBrowseWords) -> Stack<'static> {
    Stack::new().fill().scroll(Scroll::vertical()).pad(Pad::Regular).gap(Gap::Section).label(browse.filters.clone())
}

/// The filter pane without a font list: every category, the form with nothing picked, and no counts.
fn idle_filters(ui: &mut Ui, panel: &FontsPanelWords, browse: &FontsBrowseWords, format: &Format) {
    let mut rows = vec![(None, browse.all_categories.clone(), None)];
    rows.extend(Category::ALL.iter().map(|category| (Some(*category), panel.category(*category).clone(), None)));
    choice_list(ui, browse.category.clone(), format, &mut None, &rows);
    FieldGroup::new(browse.filters.clone()).gap(Gap::Stack).show(ui, |ui, _| {
        for (label, any) in [(&browse.script, &browse.any_script), (&browse.language, &browse.any_language)] {
            choice_field(ui, label, &mut (), &[Entry::new((), any.clone())], false);
        }
        choice_field(ui, &browse.card_sample, &mut Preset::Sentence, &presets(browse).map(|(preset, name)| Entry::new(preset, name)), false);
    });
    Checkbox::new(Bind::bound(&mut false)).label(browse.hide_installed.clone()).show(ui);
}

/// The panel while the host reads its fonts: its tabs, its toolbar and its filters, which take no input yet, round the
/// list's placeholders. `columns` are those of the head and of the main part where the panel is no `column`, and
/// `points` the sample size it starts with.
pub(crate) fn loading_panel(ui: &mut Ui, column: bool, columns: [&'static [ColumnWidth]; 2], points: f32) {
    let env = Env::of(ui);
    let (browse, format) = (env.words::<FontsBrowseWords>(), env.format());
    let tabs = |ui: &mut Ui| {
        Stack::new().fill_width().gap(Gap::None).id_salt("tab-row").show(ui, |ui, _| {
            tab_row(ui, &browse, format, Tab::Catalogue, [None, None], column);
        });
    };
    let toolbar = |ui: &mut Ui| {
        Stack::new().fill_width().pad(Pad::Regular).id_salt("toolbar").show(ui, |ui, _| {
            let search = |ui: &mut Ui| {
                let field = TextField::search(browse.search.clone(), Bind::given(String::new())).placeholder(browse.search_catalogue.clone());
                field.sizing(Sizing::FillWidth).show(ui);
            };
            if !column && ui.available_width() >= INLINE_SAMPLE {
                Grid::new(&INLINE_TOOLBAR).fill_width().show(ui, |ui, _| {
                    search(ui);
                    let sample = TextField::new(browse.sample_text.clone(), Bind::given(String::new())).placeholder(browse.sample_text.clone());
                    sample.sizing(Sizing::FillWidth).show(ui);
                    size_slider(ui, &browse, &mut f64::from(points));
                });
                return;
            }
            Row::new().fill_width().show(ui, |ui, _| {
                search(ui);
                if column {
                    FiltersButton::new(browse.filters.clone(), None, false).show(ui);
                }
                IconButton::new(IconId::new("text")).label(browse.sample_text.clone()).show(ui);
            });
        });
    };
    // The controls read as they do once the fonts are there.
    let read_only = |overrides: &mut Overrides| overrides.read_only = Some(true);
    with_env(ui, read_only, |ui| {
        Stack::new().fill().gap(Gap::None).show(ui, |ui, _| {
            if column {
                tabs(ui);
                toolbar(ui);
                Divider::horizontal().show(ui);
                loading_cards(ui, &browse.loading, points);
                return;
            }
            Grid::new(columns[0]).fill_width().gap(Gap::None).show(ui, |ui, _| {
                tabs(ui);
                toolbar(ui);
            });
            Divider::horizontal().show(ui);
            Grid::new(columns[1]).fill().gap(Gap::None).show(ui, |ui, _| {
                filter_pane(&browse).show(ui, |ui, _| idle_filters(ui, &env.words::<FontsPanelWords>(), &browse, format));
                Divider::vertical().show(ui);
                Stack::new().fill().gap(Gap::None).show(ui, |ui, _| loading_cards(ui, &browse.loading, points));
            });
        });
    });
}

/// A labelled select over `current`.
fn choice_field<T: Clone + PartialEq + Send + Sync + 'static>(ui: &mut Ui, label: &Label, current: &mut T, entries: &[Entry<T>], searchable: bool) {
    Field::new(label.clone()).show(ui, |ui, _| {
        let mut select = Select::new(label.clone(), Bind::bound(current), entries).sizing(Sizing::FillWidth);
        if searchable {
            select = select.searchable();
        }
        select.show(ui);
    });
}

/// The rows of a [`choice_list`], by position.
struct Choices(usize);

impl DisplayOrder<usize> for Choices {
    fn len(&self) -> usize {
        self.0
    }

    fn key(&self, at: usize) -> usize {
        at
    }
}

impl ItemSource<usize> for Choices {}

/// A titled list that picks `current` from `rows`, each with its count, if it has one, at the end. In high contrast an
/// outline shows the picked row as well as its fill.
fn choice_list<T: Clone + PartialEq>(ui: &mut Ui, label: Label, format: &Format, current: &mut T, rows: &[(T, Label, Option<usize>)]) {
    let outlined = Env::of(ui).view().contrast() == Contrast::High;
    Stack::new().fill_width().show(ui, |ui, _| {
        Text::new(label.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        let at = rows.iter().position(|(value, ..)| value == current);
        let selection = at.map_or_else(Selection::default, Selection::single);
        let out =
            List::new(label.clone()).natural_height(true).selection(Bind::given(selection)).show_items(ui, &Choices(rows.len()), &mut |at, _| {
                let Some((value, name, count)) = rows.get(*at) else { return ListRow::new(Label::Empty) };
                let row = ListRow::new(name.clone());
                let row = if let Some(count) = count { row.trailing(Label::from(format.integer(*count as u64))) } else { row };
                if outlined && value == current { row.outline(Tone::Neutral) } else { row }
            });
        for event in out.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some((value, ..)) = keys.into_iter().last().and_then(|at| rows.get(at))
            {
                *current = value.clone();
            }
        }
    });
}

/// One line of the panel's padding, with a control's padding above and below it.
fn padded_line(ui: &mut Ui, mut show: impl FnMut(&mut Ui)) {
    Stack::new().fill_width().pad(Pad::Regular).pad_edges(PadEdges::Inline).show(ui, |ui, _| {
        Stack::new().fill_width().pad(Pad::Control).pad_edges(PadEdges::Block).show(ui, |ui, _| {
            Row::new().fill_width().show(ui, |ui, _| show(ui));
        });
    });
}

/// The list while its fonts are read: what is happening, and placeholders the size of cards with samples `points` large,
/// each fainter than the one above, as many as there is room for.
pub(crate) fn loading_cards(ui: &mut Ui, what: &Label, points: f32) {
    padded_line(ui, |ui| {
        Spinner::new().label(what.clone()).show(ui);
        Text::new(what.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    });
    Divider::horizontal().show(ui);
    Stack::new().fill().gap(Gap::None).show(ui, |ui, _| {
        for at in 0..PLACEHOLDERS {
            let shown = CardPlaceholder::new(points, at).id_salt(("placeholder", at)).show(ui);
            if ui.available_height() < shown.rect.height() {
                break;
            }
        }
    });
}

/// The question about downloads, under the list. Returns the answer in the pass it is given; `focuses` moves the
/// keyboard to Allow Downloads.
fn consent_card(ui: &mut Ui, question: &ConsentQuestion, focuses: bool) -> Option<bool> {
    let mut answer = None;
    Stack::new().fill_width().pad(Pad::Regular).show(ui, |ui, _| {
        let answers = ConsentAnswers::new(question.title.clone(), question.not_now.clone(), question.allow.clone(), focuses);
        let flat = |overrides: &mut Overrides| {
            overrides.values.set(NoticeCardLook::Flat);
        };
        with_env(ui, flat, |ui| {
            Notice::new(Tone::Info, question.text.clone())
                .title(question.title.clone())
                .icon(NoticeIcon::Custom(IconSpec::svg(IconId::new("globe"))))
                .layout(NoticeLayout::Card)
                .plain_title()
                .sizing(Sizing::FillWidth)
                .content(answers, |out| answer = answer.or(out.answer))
                .announce(Politeness::Polite)
                .show(ui);
        });
    });
    answer
}
