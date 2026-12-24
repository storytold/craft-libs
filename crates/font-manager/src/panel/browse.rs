//! The tabs and search, the filters, the sample toolbar and the list of family cards.

#[cfg(feature = "suite")]
pub(crate) mod stories;

pub(crate) mod cards;

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use craft_behavior::{ColumnWidth, DisplayOrder, Flow, ItemSource, Metrics, Proposal, Selection, SelectionChange, SpanLayout};
use craft_host::Host;
use craft_i18n::{Folder, Format};
use craft_theme::variant::{Emphasis, Tone};
use craft_ui::buttons::{Button, Link, ToggleButton};
use craft_ui::choice::{Checkbox, Radio, RadioGroup};
use craft_ui::contract::{
    Access, Bind, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, Entry, ItemOutput,
    MeasureCx, Name, NoValue, Outcome, PartsCx, Politeness, Props as _, Role, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    Sizing, WrapWidth, clicked,
};
use craft_ui::display::{Badge, Progress, Shade, Spinner, Text};
use craft_ui::form::{SliderField, SliderFieldLayout};
use craft_ui::layout::place_in_flow;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::notices::{Notice, NoticeAction, NoticeLayout};
use craft_ui::pickers::Select;
use craft_ui::primitives::TextRun;
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::sections::Section;
use craft_ui::style::{ComponentStyle, Ink, RuleKind, Stateful, StyleCx, TextLook, TypeRole, Variant};
use craft_ui::tabs::{DialogTabLook, Tab as TabItem, TabStrip};
use craft_ui::text::TextField;
use egui::{Id, Pos2, Rect, Response, Ui, Vec2};

use crate::Source;
use crate::index::{Category, Family, Index, ProblemKind, source_label};
use crate::installed::{InstalledFamily, same_family_name};
use crate::panel::app::{
    Detail, FontsPanel, FontsPanelWords, Origin, Pending, Preset, ShowFilter, Tab, category_label, family_key, regular, source_name, style_count,
};
use crate::panel::faces::Owner;
use crate::panel::jobs::Kind;
use crate::panel::samples;
use crate::panel::specimen::{FontSample, HeldFace};
use crate::panel::subsets::{Row as SubsetRow, Subsets};

/// The most source problems the panel spells out.
const SOURCE_NOTICES: usize = 4;

/// The day a font list was issued, `YYYY-MM-DD` in every language.
pub(crate) fn issued_date(unix: u64) -> String {
    i64::try_from(unix).ok().and_then(|s| chrono::DateTime::from_timestamp(s, 0)).map_or_else(String::new, |d| d.date_naive().to_string())
}
/// How often a pass is asked for while the installed fonts are being read.
pub(crate) const SCAN_POLL_SECONDS: f64 = 0.1;

pub use cards::{CardData, CardEvent, CardKey, CardKeys, CardState, FamilyCard, FamilyCardStyle, FamilyCards, FamilyCardsStyle};

craft_ui::words! {
    /// The words of the panel's tabs, filters, toolbar, notes and family cards.
    pub struct FontsBrowseWords {
        tabs: "fontsBrowse.tabs" = "Fonts";
        tab_browse: "fontsBrowse.tabBrowse" = "Browse";
        tab_installed: "fontsBrowse.tabInstalled" = "Installed";
        search: "fontsBrowse.search" = "Search";
        search_catalogue: "fontsBrowse.searchCatalogue" = "Search fonts by name";
        search_installed: "fontsBrowse.searchInstalled" = "Search installed fonts";
        filters: "fontsBrowse.filters" = "Filters";
        downloads: "fontsBrowse.downloads" = "Downloads";
        allow_downloads: "fontsBrowse.allowDownloads" = "Allow downloads";
        downloads_hint: "fontsBrowse.downloadsHint" = "From each font's source, only when you install or preview a font.";
        system_fonts: "fontsBrowse.systemFonts" = "System fonts";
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
        show: "fontsBrowse.show" = "Show";
        all_fonts: "fontsBrowse.allFonts" = "All fonts";
        installed: "fontsBrowse.installed" = "Installed";
        not_installed: "fontsBrowse.notInstalled" = "Not installed";
        clear_filters: "fontsBrowse.clearFilters" = "Clear filters";
        installed_note: "fontsBrowse.installedNote" = "Every Craft app uses the fonts in the font store. System fonts are added and removed with your system's own font tools.";
        sample: "fontsBrowse.sample" = "Sample";
        sentence: "fontsBrowse.sentence" = "Sentence";
        alphabet: "fontsBrowse.alphabet" = "Alphabet";
        numerals: "fontsBrowse.numerals" = "Numerals";
        sample_text: "fontsBrowse.sampleText" = "Sample text";
        selected_text: "fontsBrowse.selectedText" = "Selected text";
        size: "fontsBrowse.size" = "Size";
        downloads_off: "fontsBrowse.downloadsOff" = "Downloads are off";
        installs_off_text: "fontsBrowse.installsOffText" = "Nothing is installed until you allow downloads.";
        previews_unavailable: "fontsBrowse.previewsUnavailable" = "Font previews are unavailable";
        previews_unreachable: template "fontsBrowse.previewsUnreachable" = "Can't reach the preview server {server}: {error}. Check the address in Settings → Advanced.";
        downloads_off_text: "fontsBrowse.downloadsOffText" = "Fonts that aren't installed show a sample once you preview them. Nothing is downloaded until you allow it.";
        cards: "fontsBrowse.cards" = "Families";
        no_match: "fontsBrowse.noMatch" = "No fonts match";
        no_match_hint: "fontsBrowse.noMatchHint" = "Try another name, or fewer filters.";
        clear_search: "fontsBrowse.clearSearch" = "Clear search and filters";
        indexes_unreadable: template "fontsBrowse.indexesUnreadable" = "The font indexes can't be read: {error}";
        sources_failed: count "fontsBrowse.sourcesFailed" = "{n} font source couldn't be loaded" | "{n} font sources couldn't be loaded";
        source_error: template "fontsBrowse.sourceError" = "{source}: {error}";
        try_again: "fontsBrowse.tryAgain" = "Try again";
        /// `{date}`: when the font list in use was issued.
        list_unreachable_dated: template "fontsBrowse.listUnreachableDated" = "Couldn't check for a newer font list. Showing the list from {date}.";
        list_unreachable: "fontsBrowse.listUnreachable" = "Couldn't check for a newer font list. Showing the built-in list.";
        list_not_verified: "fontsBrowse.listNotVerified" = "A newer font list failed its check, so it wasn't used.";
        list_rollback: "fontsBrowse.listRollback" = "The font list offered is older than the one in use, so it wasn't used.";
        list_needs_app: "fontsBrowse.listNeedsApp" = "A newer font list needs an app update.";
        list_incomplete: "fontsBrowse.listIncomplete" = "A newer font list couldn't be used in full, so the list in use stays.";
        looking: "fontsBrowse.looking" = "Looking for installed fonts…";
        no_installed: "fontsBrowse.noInstalled" = "No installed fonts match";
        installed_empty: "fontsBrowse.installedEmpty" = "Fonts you install from Browse go here, for every Craft app.";
        try_name: "fontsBrowse.tryName" = "Try another name.";
        installing: "fontsBrowse.installing" = "Installing";
        removing: "fontsBrowse.removing" = "Removing";
        downloading: "fontsBrowse.downloading" = "Downloading";
        updating_system_fonts: "fontsBrowse.updatingSystemFonts" = "Updating system fonts";
        progress: template "fontsBrowse.progress" = "{what} {percent} %";
        working: template "fontsBrowse.working" = "{what}…";
        retry: "fontsBrowse.retry" = "Retry";
        failed_install: "fontsBrowse.failedInstall" = "Couldn't install";
        failed_remove: "fontsBrowse.failedRemove" = "Couldn't remove";
        failed_download: "fontsBrowse.failedDownload" = "Couldn't download";
        failed_system_fonts: "fontsBrowse.failedSystemFonts" = "Couldn't update system fonts";
        install: "fontsBrowse.install" = "Install";
        install_family: template "fontsBrowse.installFamily" = "Install {family}";
        install_options: "fontsBrowse.installOptions" = "More install options";
        install_all_apps: "fontsBrowse.installAllApps" = "Install for all apps";
        install_craft_apps: "fontsBrowse.installCraftApps" = "Install for Craft apps only";
        preview: "fontsBrowse.preview" = "Preview";
        preview_family: template "fontsBrowse.previewFamily" = "Preview {family}";
        apply: "fontsBrowse.apply" = "Apply";
        apply_family: template "fontsBrowse.applyFamily" = "Apply {family}";
        cancel: "fontsBrowse.cancel" = "Cancel";
        cancel_family: template "fontsBrowse.cancelFamily" = "Cancel the download of {family}";
        remove: "fontsBrowse.remove" = "Remove";
        remove_family: template "fontsBrowse.removeFamily" = "Remove {family}";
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

/// The words and number format a pass builds cards from.
pub(crate) struct Texts<'a> {
    pub panel: &'a FontsPanelWords,
    pub browse: &'a FontsBrowseWords,
    pub format: &'a Format,
}

impl Texts<'_> {
    fn styles(&self, n: usize) -> String {
        self.panel.styles.text(n as u64, &self.format.integer(n as u64))
    }

    fn families(&self, n: usize) -> String {
        self.panel.families.text(n as u64, &self.format.integer(n as u64))
    }
}

/// The tabs' share of the top bar beside the search field.
const TABS_SHARE: f32 = 2.0;
/// The search field's share of the top bar beside the tabs.
const SEARCH_SHARE: f32 = 1.0;
const TOP_BAR: [ColumnWidth; 2] = [ColumnWidth::fill(TABS_SHARE), ColumnWidth::fill(SEARCH_SHARE)];
/// Room for outward layout rounding so the Filters toggle stays beside the search field.
const SEARCH_WIDTH_ROUNDING_ALLOWANCE: f32 = 0.5;

impl FontsPanel {
    pub(crate) fn top_bar(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, format: &Format, search: Id) {
        Grid::new(&TOP_BAR).fill_width().show(ui, |ui, _| {
            self.tabs(ui, browse, format);
            self.search_field(ui, browse, search, None);
        });
    }

    /// The top bar of a narrow panel: the tabs, and under them the search field with the button that shows the filters
    /// in place of the list. Typing in the field shows the list again.
    pub(crate) fn column_top_bar(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, format: &Format, search: Id) {
        self.tabs(ui, browse, format);
        Row::new().fill_width().wrap(true).wrap_width(WrapWidth::Room).show(ui, |ui, _| {
            let toggle = ToggleButton::new(browse.filters.clone(), Bind::given(self.filters_open));
            let reserve = toggle.with_changes(ui).measure_in(ui, Proposal::Ideal).x + ui.spacing().item_spacing.x;
            if self.search_field(ui, browse, search, Some(reserve)) {
                self.filters_open = false;
            }
            ToggleButton::new(browse.filters.clone(), Bind::bound(&mut self.filters_open)).show(ui);
        });
    }

    fn tabs(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, format: &Format) {
        let counts = [self.catalogue.as_ref().map_or(0, |c| c.index.families().len()), self.installed.len()];
        let out = TabStrip::new(browse.tabs.clone()).kind(Env::of(ui).get::<DialogTabLook>().kind()).shown(self.tab).show_items(
            ui,
            &Tabs,
            &mut |tab, _| {
                let (label, count) = match tab {
                    Tab::Catalogue => (&browse.tab_browse, counts[0]),
                    Tab::Installed => (&browse.tab_installed, counts[1]),
                };
                TabItem::new(label.clone()).detail(Label::from(format.integer(count as u64)))
            },
        );
        for event in out.response.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(tab) = keys.into_iter().last()
            {
                self.set_tab(tab);
            }
        }
    }

    /// The tab's search field; whether its text changed.
    fn search_field(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, search: Id, reserve: Option<f32>) -> bool {
        let (text, hint) = match self.tab {
            Tab::Catalogue => (&mut self.query.text, &browse.search_catalogue),
            Tab::Installed => (&mut self.installed_text, &browse.search_installed),
        };
        let before = text.clone();
        let mut field = TextField::search(browse.search.clone(), Bind::bound(text)).placeholder(hint.clone()).id(search).with_changes(ui);
        if let Some(reserve) = reserve {
            let mut size = field.measure_in(ui, Proposal::Ideal);
            let room = ui.available_rect_before_wrap().width();
            if room.is_finite() {
                let beside = room - reserve;
                size.x = if beside >= size.x { beside - SEARCH_WIDTH_ROUNDING_ALLOWANCE } else { room };
            }
            let rect = place_in_flow(ui, size);
            field.show_at(ui, rect);
        } else {
            field.show(ui);
        }
        *text != before
    }

    pub(crate) fn filters(&mut self, ui: &mut Ui, texts: &Texts<'_>) {
        let browse = texts.browse;
        Stack::new().fill().scroll(Scroll::vertical()).label(browse.filters.clone()).show(ui, |ui, _| {
            match self.tab {
                Tab::Catalogue => self.catalogue_filters(ui, texts),
                Tab::Installed => self.installed_filters(ui, texts),
            }
            if self.downloads_switch {
                Section::fixed(browse.downloads.clone()).id_salt("downloads").show(ui, |ui, _| {
                    let mut allowed = self.allowed();
                    let before = allowed;
                    Checkbox::new(Bind::bound(&mut allowed)).label(browse.allow_downloads.clone()).show(ui);
                    if allowed != before && !self.refuses_injected(true) {
                        let _ = self.set_downloads_allowed(allowed);
                    }
                    Text::new(browse.downloads_hint.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                });
            }
            if self.installer.available_to_all_supported() {
                Section::fixed(browse.system_fonts.clone()).id_salt("system-fonts").show(ui, |ui, _| {
                    let mut on = self.craft_apps_only;
                    Checkbox::new(Bind::bound(&mut on)).label(browse.craft_apps_only.clone()).show(ui);
                    if on != self.craft_apps_only {
                        self.set_craft_apps_only(on);
                    }
                    Text::new(browse.craft_apps_only_hint.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                });
            }
        });
    }

    fn catalogue_filters(&mut self, ui: &mut Ui, texts: &Texts<'_>) {
        let (browse, panel) = (texts.browse, texts.panel);
        let Ok(c) = &self.catalogue else { return };
        let index = Arc::clone(&c.index);
        let languages: Vec<usize> = c.search.languages().to_vec();
        let scripts: Vec<usize> = c.search.scripts().to_vec();

        let mut rows = vec![(None, browse.all_categories.clone(), self.category_counts[0])];
        rows.extend(
            Category::ALL
                .iter()
                .enumerate()
                .map(|(n, c)| (Some(*c), panel.category(*c).clone(), self.category_counts.get(n + 1).copied().unwrap_or(0))),
        );
        Section::fixed(browse.category.clone()).id_salt("category").show(ui, |ui, _| {
            radio_column(ui, browse.category.clone(), texts.format, &mut self.query.category, &rows);
        });

        let mut entries = vec![Entry::new(None, browse.any_language.clone())];
        entries.extend(languages.iter().filter_map(|&i| {
            let l = index.languages().get(i)?;
            let label = match l.autonym.as_deref() {
                Some(autonym) if autonym != l.name => format!("{} · {autonym}", l.name),
                _ => l.name.clone(),
            };
            Some(Entry::new(Some(i), label))
        }));
        Section::fixed(browse.language.clone()).id_salt("language").show(ui, |ui, _| {
            Select::new(browse.language.clone(), Bind::bound(&mut self.query.language), &entries).searchable().sizing(Sizing::FillWidth).show(ui);
        });

        let mut entries = vec![Entry::new(None, browse.any_script.clone())];
        entries.extend(scripts.iter().filter_map(|&i| index.scripts().get(i)).map(|s| Entry::new(Some(s.id.clone()), s.name.clone())));
        Section::fixed(browse.script.clone()).id_salt("script").show(ui, |ui, _| {
            Select::new(browse.script.clone(), Bind::bound(&mut self.query.script), &entries).show(ui);
        });

        if index.sources().len() > 1 {
            let mut entries = vec![Entry::new(None, browse.all_sources.clone())];
            entries.extend(index.sources().iter().map(|s| Entry::new(Some(s.id.clone()), s.name.clone())));
            Section::fixed(browse.source.clone()).id_salt("source").show(ui, |ui, _| {
                Select::new(browse.source.clone(), Bind::bound(&mut self.source), &entries).show(ui);
            });
        }

        let rows = [
            (ShowFilter::All, browse.all_fonts.clone(), self.show_counts[0]),
            (ShowFilter::Installed, browse.installed.clone(), self.show_counts[1]),
            (ShowFilter::NotInstalled, browse.not_installed.clone(), self.show_counts[2]),
        ];
        Section::fixed(browse.show.clone()).id_salt("show").show(ui, |ui, _| {
            radio_column(ui, browse.show.clone(), texts.format, &mut self.show, &rows);
        });

        let filtered = self.query.category.is_some()
            || self.query.language.is_some()
            || self.query.script.is_some()
            || self.show != ShowFilter::All
            || self.source.is_some();
        if filtered && clicked(&Link::new(browse.clear_filters.clone()).show(ui)) {
            self.clear_filters();
        }
    }

    fn clear_filters(&mut self) {
        self.query.category = None;
        self.query.language = None;
        self.query.script = None;
        self.source = None;
        self.show = ShowFilter::All;
    }

    fn installed_filters(&mut self, ui: &mut Ui, texts: &Texts<'_>) {
        let browse = texts.browse;
        let store = self.installed.iter().filter(|f| f.source == Source::Store).count();
        let rows = [
            (Origin::All, browse.all_sources.clone(), self.installed.len()),
            (Origin::Store, texts.panel.font_store.clone(), store),
            (Origin::System, texts.panel.system.clone(), self.installed.len() - store),
        ];
        Section::fixed(browse.source.clone()).id_salt("origin").show(ui, |ui, _| {
            radio_column(ui, browse.source.clone(), texts.format, &mut self.origin, &rows);
            Text::new(browse.installed_note.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        });
    }

    /// Shows the toolbar, notices and cards. Returns the range of visible catalogue cards, if any.
    pub(crate) fn main(&mut self, ui: &mut Ui, texts: &Texts<'_>, folder: &Folder, host: Option<&Arc<Host>>, column: bool) -> Option<Range<usize>> {
        let shown = Stack::new().fill().show(ui, |ui, _| {
            self.toolbar(ui, texts.browse, column);
            let typed = &self.settings.sample;
            self.subsets.typed(format!("{:?}\n{:?}\n{typed}", self.settings.preset, self.query.language));
            self.problem_notice(ui, texts.panel);
            if let Some((server, error)) = self.subsets.unreachable() {
                let text = texts.browse.previews_unreachable.fill(&[("server", server), ("error", error)]);
                Notice::new(Tone::Warn, Label::from(text)).id_salt("previews").title(texts.browse.previews_unavailable.clone()).show(ui);
            }
            match self.tab {
                Tab::Catalogue => {
                    self.download_note(ui, texts.browse);
                    self.catalogue_list(ui, texts, host)
                }
                Tab::Installed => {
                    self.installed_list(ui, texts, folder, host);
                    None
                }
            }
        });
        shown.inner.flatten()
    }

    fn toolbar(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, column: bool) {
        if column {
            Row::new().fill_width().wrap(true).wrap_width(WrapWidth::Room).show(ui, |ui, _| {
                self.preset_field(ui, browse);
                self.size_field(ui, browse);
            });
            self.sample_field(ui, browse);
            return;
        }
        Row::new().fill_width().show(ui, |ui, _| {
            self.preset_field(ui, browse);
            self.sample_field(ui, browse);
            self.size_field(ui, browse);
        });
    }

    fn preset_field(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        let presets = [
            Entry::new(Preset::Sentence, browse.sentence.clone()),
            Entry::new(Preset::Alphabet, browse.alphabet.clone()),
            Entry::new(Preset::Numerals, browse.numerals.clone()),
        ];
        let before = self.settings.preset;
        Select::new(browse.sample.clone(), Bind::bound(&mut self.settings.preset), &presets).enabled(self.selected_text.is_none()).show(ui);
        if self.settings.preset != before {
            self.settings.sample.clear();
        }
    }

    /// The user's sample text; read only, with the host's selected text, while there is one.
    fn sample_field(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        if let Some(text) = &self.selected_text {
            TextField::new(browse.selected_text.clone(), Bind::given(text.clone())).id_salt("selected-text").read_only(true).show(ui);
            return;
        }
        let index = self.index();
        let latin = index.as_ref().and_then(|index| index.sample("Latn")).map(|sample| sample.text.as_str());
        let hint = self.sample_for(latin, ["Latn"]);
        TextField::new(browse.sample_text.clone(), Bind::bound(&mut self.settings.sample)).placeholder(Label::from(hint)).show(ui);
    }

    fn size_field(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        let mut size = f64::from(self.settings.size);
        let mut field = SliderField::new(browse.size.clone(), Bind::bound(&mut size), 12.0..=120.0)
            .unit_kind(UnitKind::Points)
            .layout(SliderFieldLayout::Inline)
            .with_changes(ui);
        if ui.layout().main_wrap() {
            let mut extent = field.measure_in(ui, Proposal::Ideal);
            extent.x = extent.x.min(ui.max_rect().width());
            let rect = place_in_flow(ui, extent);
            field.show_at(ui, rect);
        } else {
            field.show(ui);
        }
        self.settings.size = size as f32;
    }

    /// The last problem, above the list or above the filters of a narrow panel.
    pub(crate) fn problem_notice(&self, ui: &mut Ui, words: &FontsPanelWords) {
        if self.detail.is_some() {
            return;
        }
        for (salt, label) in self.notice_labels(ui, words, None).into_iter().flatten() {
            Notice::new(Tone::Bad, label).id_salt(salt).announce(Politeness::Assertive).show(ui);
        }
    }

    fn download_note(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        if self.allowed() || self.settings.hide_download_note {
            return;
        }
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

    fn catalogue_list(&mut self, ui: &mut Ui, texts: &Texts<'_>, host: Option<&Arc<Host>>) -> Option<Range<usize>> {
        let browse = texts.browse;
        let index = match &self.catalogue {
            Ok(c) => Arc::clone(&c.index),
            Err(error) => {
                Notice::new(Tone::Bad, Label::from(browse.indexes_unreadable.fill(&[("error", error.as_str())]))).show(ui);
                return None;
            }
        };
        self.source_problems(ui, texts, &index, host);
        Text::new(Label::from(texts.families(self.results.len()))).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
        if self.results.is_empty() {
            self.empty(ui, browse, &browse.no_match, &browse.no_match_hint, true);
            return None;
        }
        let results = self.results.clone();
        let shown = {
            let me = &*self;
            let keys = CardKeys::new(&results, CardKey::Index, |i| index.families().get(i).map(|f| f.family.as_str()));
            FamilyCards::new(browse.cards.clone()).id_salt(("catalogue-cards", me.index_generation)).show_items(ui, &keys, &mut |key, _| {
                FamilyCard::new(match key {
                    CardKey::Index(i) => me.catalogue_card(&index, *i, texts),
                    CardKey::Installed(..) => CardData::empty(),
                })
            })
        };
        for event in shown.events {
            match event {
                CollectionEvent::Activate(CardKey::Index(i)) => self.open_detail(Detail::Family(i)),
                CollectionEvent::Item(CardKey::Index(i), CardEvent::Install(share)) => self.ask(host, Pending::Install(i, share)),
                CollectionEvent::Item(CardKey::Index(i), CardEvent::Preview) => self.ask(host, Pending::Preview(i)),
                CollectionEvent::Item(_, CardEvent::Cancel(id)) => self.jobs.cancel(id),
                CollectionEvent::Item(CardKey::Index(i), CardEvent::Apply) => {
                    self.applied = index.families().get(i).and_then(|f| regular(&self.installs.faces(&f.source, &f.family)).cloned());
                }
                CollectionEvent::Item(CardKey::Index(i), CardEvent::Retry) => {
                    let retry = index
                        .families()
                        .get(i)
                        .and_then(|f| self.failed.get(&family_key(&f.source, &f.family)))
                        .and_then(|failure| failure.retry.clone());
                    if let Some(retry) = retry {
                        self.retry(host, retry);
                    }
                }
                _ => {}
            }
        }
        Some(shown.visible)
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

    /// Sources that couldn't be loaded, one note each above the list; the others show as usual.
    fn source_problems(&mut self, ui: &mut Ui, texts: &Texts<'_>, index: &Index, host: Option<&Arc<Host>>) {
        let browse = texts.browse;
        let (list, problems): (Vec<_>, Vec<_>) = index.problems().iter().partition(|p| p.kind != ProblemKind::Source);
        let retry = self.allowed() && !self.fetching_sources();
        let mut again = false;
        for (at, problem) in list.iter().enumerate() {
            let words = match problem.kind {
                ProblemKind::Unreachable => match index.issued() {
                    Some(issued) => Label::from(browse.list_unreachable_dated.fill(&[("date", &issued_date(issued))])),
                    None => browse.list_unreachable.clone(),
                },
                ProblemKind::NotVerified => browse.list_not_verified.clone(),
                ProblemKind::Rollback => browse.list_rollback.clone(),
                ProblemKind::NeedsNewerApp => browse.list_needs_app.clone(),
                _ => browse.list_incomplete.clone(),
            };
            let tone = if problem.kind == ProblemKind::Unreachable { Tone::Info } else { Tone::Warn };
            let mut notice = Notice::new(tone, words).id_salt(SOURCE_NOTICES + at);
            if retry {
                notice = notice.action(NoticeAction::new(browse.try_again.clone()));
            }
            again |= notice.show(ui).action == Some(0);
        }
        if !problems.is_empty() {
            let title = browse.sources_failed.text(problems.len() as u64, &texts.format.integer(problems.len() as u64));
            for (at, problem) in problems.iter().take(SOURCE_NOTICES).enumerate() {
                let message = browse.source_error.fill(&[("source", problem.name.as_str()), ("error", problem.error.as_str())]);
                let mut notice = Notice::new(Tone::Warn, Label::from(message)).id_salt(at);
                if at == 0 {
                    notice = notice.title(Label::from(title.clone()));
                }
                if retry {
                    notice = notice.action(NoticeAction::new(browse.try_again.clone()));
                }
                again |= notice.show(ui).action == Some(0);
            }
        }
        if again {
            self.fetch_sources(host);
        }
    }

    fn installed_list(&mut self, ui: &mut Ui, texts: &Texts<'_>, folder: &Folder, host: Option<&Arc<Host>>) {
        let browse = texts.browse;
        if !self.catalog.is_ready() {
            Row::new().show(ui, |ui, _| {
                Spinner::new().label(browse.looking.clone()).show(ui);
                Text::new(browse.looking.clone()).shade(Shade::Muted).show(ui);
            });
            craft_ui::runtime::frame::request_repaint_after(ui.ctx(), SCAN_POLL_SECONDS);
            return;
        }
        let shown = self.installed_shown(folder);
        Text::new(Label::from(texts.families(shown.len()))).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
        if shown.is_empty() {
            let hint = if self.origin == Origin::Store && self.installed_text.trim().is_empty() { &browse.installed_empty } else { &browse.try_name };
            self.empty(ui, browse, &browse.no_installed, hint, false);
            return;
        }
        let events = {
            let me = &*self;
            let key = |i: usize| me.installed.get(i).map_or(CardKey::Index(i), |f| CardKey::Installed(f.name.to_lowercase(), f.source));
            let keys = CardKeys::new(&shown, key, |i| me.installed.get(i).map(|f| f.name.as_str()));
            FamilyCards::new(browse.cards.clone()).show_items(ui, &keys, &mut |key, _| FamilyCard::new(me.installed_card(key, texts))).events
        };
        for event in events {
            match event {
                CollectionEvent::Activate(key) => {
                    if let Some(family) = self.installed_family(&key).cloned() {
                        // Use the recorded owner when known. Older stores can only match by the displayed name.
                        let owner = family.faces.iter().find_map(|f| self.installs.owner(f));
                        let in_index = self.index().and_then(|index| {
                            index.families().iter().position(|f| match &owner {
                                Some(key) => f.source == key.source && same_family_name(&f.family, &key.family),
                                None => same_family_name(&f.family, &family.name),
                            })
                        });
                        self.open_detail(match in_index {
                            Some(i) if family.source == Source::Store => Detail::Family(i),
                            _ => Detail::Installed(family.name.clone(), family.source),
                        });
                    }
                }
                CollectionEvent::Item(_, CardEvent::Cancel(id)) => self.jobs.cancel(id),
                CollectionEvent::Item(key, CardEvent::Remove) => {
                    if let Some(family) = self.installed_family(&key).cloned() {
                        self.remove(host, &family.name, &family.faces, true);
                    }
                }
                CollectionEvent::Item(key, CardEvent::Apply) => {
                    self.applied = self.installed_family(&key).and_then(|family| regular(&family.faces).cloned());
                }
                _ => {}
            }
        }
    }

    fn installed_family(&self, key: &CardKey) -> Option<&InstalledFamily> {
        let CardKey::Installed(name, source) = key else { return None };
        // The families are in the order of their lowercase names.
        let start = self.installed.partition_point(|family| family.name.to_lowercase() < *name);
        self.installed[start..].iter().take_while(|family| family.name.to_lowercase() == *name).find(|family| family.source == *source)
    }

    fn empty(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, title: &Label, hint: &Label, clear: bool) {
        let mut notice = Notice::new(Tone::Info, hint.clone()).title(title.clone()).layout(NoticeLayout::Centred);
        if clear {
            notice = notice.action(NoticeAction::new(browse.clear_search.clone()));
        }
        if notice.show(ui).action == Some(0) {
            self.query.text.clear();
            self.clear_filters();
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
            CardState::Installed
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
        let meta = [texts.styles(style_count(family)), category_label(texts.panel, family), source.to_owned()].join(" · ");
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
        CardData { name: family.family.clone(), meta, sample, points: self.settings.size, curated, state, apply, cancel, face }
    }

    /// What an installed family's card shows.
    fn installed_card(&self, key: &CardKey, texts: &Texts<'_>) -> CardData {
        let Some(family) = self.installed_family(key) else { return CardData::empty() };
        let meta = [texts.styles(family.faces.len()), source_name(texts.panel, family.source).as_str().to_owned()].join(" · ");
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
            meta,
            sample: self.installed_sample(&family.name),
            points: self.settings.size,
            curated: true,
            state,
            apply: regular(&family.faces).is_some_and(|face| self.applies(face)),
            cancel: job.filter(|job| job.can_cancel()).map(|job| job.id),
            face: regular(&family.faces).cloned().map(|face| HeldFace::local(Owner::Installed, face, &self.catalog)),
        }
    }
}

/// A group of radio buttons over `current`, each row with its count after the name.
fn radio_column<T: Clone + PartialEq + Send + Sync + 'static>(
    ui: &mut Ui,
    label: Label,
    format: &Format,
    current: &mut T,
    rows: &[(T, Label, usize)],
) {
    RadioGroup::new(label, Bind::bound(current)).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            for (value, name, count) in rows {
                let count = format.integer(*count as u64);
                Row::new().show(ui, |ui, _| {
                    Radio::new(value.clone()).label(name.clone()).description(count.clone()).show(ui);
                    Text::new(count.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                });
            }
        });
    });
}
