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
use craft_ui::buttons::{Button, Link};
use craft_ui::choice::{Checkbox, Radio, RadioGroup};
use craft_ui::contract::{
    Access, ActivateOn, Bind, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, Entry,
    ItemOutput, MeasureCx, Name, NoValue, Outcome, PartsCx, Props as _, Role, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    Sizing, clicked,
};
use craft_ui::display::{Badge, Progress, Shade, Spinner, Text};
use craft_ui::form::{SliderField, SliderFieldLayout};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::{List, ListRow};
use craft_ui::notices::{Notice, NoticeAction, NoticeLayout};
use craft_ui::pickers::Select;
use craft_ui::primitives::TextRun;
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::runtime::focus::{self, FocusRequest};
use craft_ui::sections::Section;
use craft_ui::style::{ComponentStyle, Ink, RuleKind, Stateful, StyleCx, TextLook, TypeRole, Variant};
use craft_ui::tabs::{Tab as TabItem, TabKind, TabStrip};
use craft_ui::text::TextField;
use egui::{Id, Pos2, Rect, Response, Ui, Vec2};

use crate::Source;
use crate::index::{Category, Family, Index, source_label};
use crate::panel::app::{
    Detail, FontsPanel, FontsPanelWords, Origin, Pending, Preset, Show, Tab, category_label, family_key, regular, source_name, style_count,
};
use crate::panel::faces::Owner;
use crate::panel::jobs::Kind;
use crate::panel::samples;
use crate::panel::specimen::{FontSample, HeldFace};
use crate::panel::subsets::{Row as SubsetRow, Subsets};

/// The language filter lists this many matches under its search field.
const LANGUAGE_MATCHES: usize = 8;
/// The most source problems the panel spells out.
const SOURCE_NOTICES: usize = 4;
/// How often a pass is asked for while the installed fonts are being read.
pub(crate) const SCAN_POLL_SECONDS: f64 = 0.1;

pub use cards::{CardData, CardEvent, CardKeys, CardState, FamilyCard, FamilyCards};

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
        language_placeholder: "fontsBrowse.languagePlaceholder" = "Name in English or in the language";
        find_language: "fontsBrowse.findLanguage" = "Find a language";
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
        remove: "fontsBrowse.remove" = "Remove";
        remove_family: template "fontsBrowse.removeFamily" = "Remove {family}";
        not_curated: "fontsBrowse.notCurated" = "Not curated";
        not_curated_tip: "fontsBrowse.notCuratedTip" = "This family comes from a source you added. Craft doesn't review it.";
        card_sample: "fontsBrowse.cardSample" = "Sample";
        batch_install: "fontsBrowse.batchInstall" = "Install all shown";
        batch_stop: "fontsBrowse.batchStop" = "Stop installing";
        batch_status: template "fontsBrowse.batchStatus" = "{done} of {families} done.";
        batch_installed: count "fontsBrowse.batchInstalled" = "{n} family installed." | "{n} families installed.";
        batch_failed: count "fontsBrowse.batchFailed" = "{n} family couldn't be installed." | "{n} families couldn't be installed.";
        batch_left_out: count "fontsBrowse.batchLeftOut" = "{n} family left out." | "{n} families left out.";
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

    pub(crate) fn families(&self, n: usize) -> String {
        self.panel.families.text(n as u64, &self.format.integer(n as u64))
    }
}

/// The tabs' share of the top bar beside the search field.
const TABS_SHARE: f32 = 2.0;
/// The search field's share of the top bar beside the tabs.
const SEARCH_SHARE: f32 = 1.0;
const TOP_BAR: [ColumnWidth; 2] = [ColumnWidth::fill(TABS_SHARE), ColumnWidth::fill(SEARCH_SHARE)];

impl FontsPanel {
    pub(crate) fn top_bar(&mut self, ui: &mut Ui, browse: &FontsBrowseWords, format: &Format, search: Id) {
        Grid::new(&TOP_BAR).fill_width().show(ui, |ui, _| {
            let counts = [self.catalogue.as_ref().map_or(0, |c| c.index.families().len()), self.installed.len()];
            let out = TabStrip::new(browse.tabs.clone()).kind(TabKind::Text).shown(self.tab).show_items(ui, &Tabs, &mut |tab, _| {
                let (label, count) = match tab {
                    Tab::Catalogue => (&browse.tab_browse, counts[0]),
                    Tab::Installed => (&browse.tab_installed, counts[1]),
                };
                TabItem::new(label.clone()).detail(Label::from(format.integer(count as u64)))
            });
            for event in out.response.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                    && let Some(tab) = keys.into_iter().last()
                {
                    self.set_tab(tab);
                }
            }
            let (text, hint) = match self.tab {
                Tab::Catalogue => (&mut self.query.text, &browse.search_catalogue),
                Tab::Installed => (&mut self.installed_text, &browse.search_installed),
            };
            TextField::search(browse.search.clone(), Bind::bound(text)).placeholder(hint.clone()).id(search).show(ui);
        });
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
                    if allowed != before {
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
        let matches = c.search.languages(&self.language_text);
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

        Section::fixed(browse.language.clone()).id_salt("language").show(ui, |ui, _| {
            TextField::search(browse.find_language.clone(), Bind::bound(&mut self.language_text))
                .placeholder(browse.language_placeholder.clone())
                .show(ui);
            let label = |i: usize| {
                index.languages().get(i).map_or_else(String::new, |l| match l.autonym.as_deref() {
                    Some(autonym) if autonym != l.name => format!("{} · {autonym}", l.name),
                    _ => l.name.clone(),
                })
            };
            // Row 0 is "Any language"; row n + 1 is language n. The chosen language stays listed while the search hides it.
            let mut rows = vec![0usize];
            rows.extend(self.query.language.filter(|l| !matches.contains(l)).map(|l| l + 1));
            rows.extend(matches.iter().take(LANGUAGE_MATCHES).map(|l| l + 1));
            let current = Selection::single(self.query.language.map_or(0, |l| l + 1));
            let any = browse.any_language.clone();
            let listed = List::<usize>::new(browse.language.clone())
                .select(SelectMode::Single)
                .activate(ActivateOn::Click)
                .allow_empty(false)
                .header(false)
                .sizing(Sizing::FillWidth)
                .natural_height(true)
                .selection(Bind::given(current))
                .show_items(ui, &CardKeys::new(&rows, |_| None), &mut |key, _| {
                    ListRow::new(if *key == 0 { any.clone() } else { Label::from(label(*key - 1)) })
                });
            for event in listed.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                    && let Some(key) = keys.into_iter().last()
                {
                    self.query.language = key.checked_sub(1);
                }
            }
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
            (Show::All, browse.all_fonts.clone(), self.show_counts[0]),
            (Show::Installed, browse.installed.clone(), self.show_counts[1]),
            (Show::NotInstalled, browse.not_installed.clone(), self.show_counts[2]),
        ];
        Section::fixed(browse.show.clone()).id_salt("show").show(ui, |ui, _| {
            radio_column(ui, browse.show.clone(), texts.format, &mut self.show, &rows);
        });

        let filtered = self.query.category.is_some()
            || self.query.language.is_some()
            || self.query.script.is_some()
            || self.show != Show::All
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
        self.show = Show::All;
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

    /// The toolbar, the notices and the cards; the positions of the catalogue cards on screen, or `None` while it shows
    /// none.
    pub(crate) fn main(&mut self, ui: &mut Ui, texts: &Texts<'_>, folder: &Folder, host: Option<&Arc<Host>>) -> Option<Range<usize>> {
        let shown = Stack::new().fill().show(ui, |ui, _| {
            self.toolbar(ui, texts.browse);
            self.subsets.typed(format!("{:?}\n{:?}\n{}", self.settings.preset, self.query.language, self.settings.sample));
            if let Some(problem) = &self.notice {
                Notice::new(Tone::Bad, Label::from(problem.text(texts.panel))).show(ui);
            }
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

    fn toolbar(&mut self, ui: &mut Ui, browse: &FontsBrowseWords) {
        Row::new().fill_width().show(ui, |ui, _| {
            let presets = [
                Entry::new(Preset::Sentence, browse.sentence.clone()),
                Entry::new(Preset::Alphabet, browse.alphabet.clone()),
                Entry::new(Preset::Numerals, browse.numerals.clone()),
            ];
            let before = self.settings.preset;
            Select::new(browse.sample.clone(), Bind::bound(&mut self.settings.preset), &presets).show(ui);
            if self.settings.preset != before {
                self.settings.sample.clear();
            }
            let index = self.index();
            let latin = index.as_ref().and_then(|index| index.sample("Latn")).map(|sample| sample.text.as_str());
            let hint = self.sample_for(latin, ["Latn"]);
            TextField::new(browse.sample_text.clone(), Bind::bound(&mut self.settings.sample)).placeholder(Label::from(hint)).show(ui);
            let mut size = f64::from(self.settings.size);
            SliderField::new(browse.size.clone(), Bind::bound(&mut size), 12.0..=120.0)
                .unit_kind(UnitKind::Points)
                .layout(SliderFieldLayout::Inline)
                .show(ui);
            self.settings.size = size as f32;
        });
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
        if out.action == Some(0) {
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
        self.batch_bar(ui, texts, &index);
        if self.results.is_empty() {
            self.focus_cards = false;
            self.empty(ui, browse, &browse.no_match, &browse.no_match_hint, true);
            return None;
        }
        let results = self.results.clone();
        let mut cards = FamilyCards::new(browse.cards.clone());
        if self.focus_cards {
            cards = cards.request_focus(FocusRequest::Take);
        }
        let shown = {
            let me = &*self;
            let keys = CardKeys::new(&results, |i| index.families().get(i).map(|f| f.family.as_str()));
            cards.show_items(ui, &keys, &mut |key, _| FamilyCard::new(me.catalogue_card(&index, *key, texts)))
        };
        // A measuring run of the pass moves no focus, so the request stands until they have it.
        if focus::has(ui.ctx(), shown.response.id) {
            self.focus_cards = false;
        }
        for event in shown.events {
            match event {
                CollectionEvent::Activate(i) => self.detail = Some(Detail::Family(i)),
                CollectionEvent::Item(i, CardEvent::Install(share)) => self.ask(host, Pending::Install(i, share)),
                CollectionEvent::Item(i, CardEvent::Preview) => self.ask(host, Pending::Preview(i)),
                CollectionEvent::Item(i, CardEvent::Retry) => {
                    let retry = index
                        .families()
                        .get(i)
                        .and_then(|f| self.failed.get(&family_key(&f.source, &f.family)))
                        .and_then(|failure| failure.retry.clone());
                    if let Some(retry) = retry {
                        self.ask(host, retry);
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
        let rows: Vec<Option<SubsetRow<'_>>> = window.clone().map(|n| self.subset_row(&index, *self.results.get(n)?)).collect();
        self.subsets.request(&index, window.start, &rows, visible);
    }

    /// The family at `i` in the index as a row drawn with a subset: `None` when it is installed or previewed whole.
    fn subset_row<'a>(&self, index: &'a Index, i: usize) -> Option<SubsetRow<'a>> {
        let family = index.families().get(i)?;
        if self.installed_by_name.contains_key(&family.family.to_lowercase())
            || self.previewed.contains_key(&family_key(&family.source, &family.family))
        {
            return None;
        }
        Some((family, self.family_sample(index, family)))
    }

    /// The sample a family of the index shows.
    pub(crate) fn family_sample(&self, index: &Index, family: &Family) -> String {
        self.sample_for(samples::of_family(index, family), family.scripts.iter().map(String::as_str))
    }

    /// The sample the installed family `name` shows: that of the index's family of the name, else the preset's.
    pub(crate) fn installed_sample(&self, name: &str) -> String {
        let index = self.index();
        let family = index.as_deref().and_then(|index| Some((index, index.family(name)?)));
        family.map_or_else(|| self.sample_for(None, []), |(index, family)| self.family_sample(index, family))
    }

    /// Sources that couldn't be loaded, one note each above the list; the others show as usual.
    fn source_problems(&mut self, ui: &mut Ui, texts: &Texts<'_>, index: &Index, host: Option<&Arc<Host>>) {
        let browse = texts.browse;
        let problems = index.problems();
        if problems.is_empty() {
            return;
        }
        let retry = self.allowed() && !self.fetching_sources();
        let title = browse.sources_failed.text(problems.len() as u64, &texts.format.integer(problems.len() as u64));
        let mut again = false;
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
            let keys = CardKeys::new(&shown, |i| me.installed.get(i).map(|f| f.name.as_str()));
            FamilyCards::new(browse.cards.clone()).show_items(ui, &keys, &mut |key, _| FamilyCard::new(me.installed_card(*key, texts))).events
        };
        for event in events {
            match event {
                CollectionEvent::Activate(i) => {
                    if let Some(family) = self.installed.get(i).cloned() {
                        let in_index =
                            self.index().and_then(|index| index.families().iter().position(|f| f.family.eq_ignore_ascii_case(&family.name)));
                        self.detail = Some(match in_index {
                            Some(i) if family.source == Source::Store => Detail::Family(i),
                            _ => Detail::Installed(family.name.clone(), family.source),
                        });
                    }
                }
                CollectionEvent::Item(i, CardEvent::Remove) => {
                    if let Some(family) = self.installed.get(i).cloned() {
                        self.remove(host, &family.name, &family.faces, true);
                    }
                }
                _ => {}
            }
        }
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
        let installed = self.installed_by_name.get(&family.family.to_lowercase()).and_then(|f| regular(f)).cloned();
        let previewed = self.previewed.get(&key).and_then(|f| regular(f)).cloned();
        let row = self.subset_row(index, i);
        let drawn = row.as_ref().is_some_and(|row| self.subsets.draws(index, row));
        let state = if let Some(job) = self.jobs.of(&family.source, &family.family) {
            CardState::Running(job.kind, job.fraction())
        } else if let Some(failure) = self.failed.get(&key) {
            CardState::Failed(failure.kind, failure.error.clone(), failure.retry.is_some())
        } else if installed.is_some() {
            CardState::Installed
        } else {
            CardState::Offer { preview: !drawn && !self.previewed.contains_key(&key), destinations: self.installer.available_to_all_supported() }
        };
        let (source, curated) = source_label(index, family);
        let meta = [texts.styles(style_count(family)), category_label(texts.panel, family), source.to_owned()].join(" · ");
        let face = match (installed, previewed) {
            (Some(face), _) => Some(HeldFace::local(Owner::Installed, face, &self.catalog)),
            (None, Some(face)) => Some(HeldFace::local(Owner::Preview, face, &self.previews)),
            (None, None) => row.as_ref().and_then(|row| self.subsets.font(index, row)).map(HeldFace::Subset),
        };
        CardData { name: family.family.clone(), meta, sample: self.family_sample(index, family), points: self.settings.size, curated, state, face }
    }

    /// What an installed family's card shows.
    fn installed_card(&self, i: usize, texts: &Texts<'_>) -> CardData {
        let Some(family) = self.installed.get(i) else { return CardData::empty() };
        let meta = [texts.styles(family.faces.len()), source_name(texts.panel, family.source).as_str().to_owned()].join(" · ");
        let state = match self.jobs.of("", &family.name) {
            Some(job) => CardState::Running(job.kind, job.fraction()),
            None => match self.failed.get(&family_key("", &family.name)) {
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
