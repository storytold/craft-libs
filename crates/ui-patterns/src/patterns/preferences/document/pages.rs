//! The pages of a settings document: StandardPage and PageInfo.

use super::super::model::{GroupColumn, PageArrangement};
use craft_i18n::Word;
use std::collections::BTreeMap;

/// A page of the usual creative-app preferences, in its order, with the id (the top-level key of the settings struct
/// that fills it) and English title each has. An app shows the pages it has settings for; [`PageInfo::new`] adds its
/// own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StandardPage {
    /// General.
    General,
    /// Interface.
    Interface,
    /// Workspace.
    Workspace,
    /// Tools.
    Tools,
    /// History Log.
    HistoryLog,
    /// File Handling.
    FileHandling,
    /// Export.
    Export,
    /// Performance.
    Performance,
    /// Scratch Disks.
    ScratchDisks,
    /// Cursors.
    Cursors,
    /// Transparency & Gamut.
    TransparencyAndGamut,
    /// Units & Rulers.
    UnitsAndRulers,
    /// Guides, Grid & Slices.
    GuidesGridAndSlices,
    /// Plug-ins.
    PlugIns,
    /// Type.
    Type,
    /// Enhanced Controls.
    EnhancedControls,
    /// Camera Raw Defaults.
    RawDefaults,
    /// Integrations.
    Integrations,
}

impl StandardPage {
    /// Every page in its order.
    pub const ALL: [StandardPage; 18] = [
        StandardPage::General,
        StandardPage::Interface,
        StandardPage::Workspace,
        StandardPage::Tools,
        StandardPage::HistoryLog,
        StandardPage::FileHandling,
        StandardPage::Export,
        StandardPage::Performance,
        StandardPage::ScratchDisks,
        StandardPage::Cursors,
        StandardPage::TransparencyAndGamut,
        StandardPage::UnitsAndRulers,
        StandardPage::GuidesGridAndSlices,
        StandardPage::PlugIns,
        StandardPage::Type,
        StandardPage::EnhancedControls,
        StandardPage::RawDefaults,
        StandardPage::Integrations,
    ];

    /// The page's id and English title: `("general", "General")`, `("historyLog", "History Log")`,
    /// `("transparencyAndGamut", "Transparency & Gamut")`, `("guidesGridAndSlices", "Guides, Grid & Slices")`,
    /// `("plugIns", "Plug-ins")`, `("rawDefaults", "Camera Raw Defaults")`, and so on.
    pub fn info(self) -> PageInfo {
        let (id, title) = match self {
            StandardPage::General => ("general", "General"),
            StandardPage::Interface => ("interface", "Interface"),
            StandardPage::Workspace => ("workspace", "Workspace"),
            StandardPage::Tools => ("tools", "Tools"),
            StandardPage::HistoryLog => ("historyLog", "History Log"),
            StandardPage::FileHandling => ("fileHandling", "File Handling"),
            StandardPage::Export => ("export", "Export"),
            StandardPage::Performance => ("performance", "Performance"),
            StandardPage::ScratchDisks => ("scratchDisks", "Scratch Disks"),
            StandardPage::Cursors => ("cursors", "Cursors"),
            StandardPage::TransparencyAndGamut => ("transparencyAndGamut", "Transparency & Gamut"),
            StandardPage::UnitsAndRulers => ("unitsAndRulers", "Units & Rulers"),
            StandardPage::GuidesGridAndSlices => ("guidesGridAndSlices", "Guides, Grid & Slices"),
            StandardPage::PlugIns => ("plugIns", "Plug-ins"),
            StandardPage::Type => ("type", "Type"),
            StandardPage::EnhancedControls => ("enhancedControls", "Enhanced Controls"),
            StandardPage::RawDefaults => ("rawDefaults", "Camera Raw Defaults"),
            StandardPage::Integrations => ("integrations", "Integrations"),
        };
        PageInfo::new(id, title)
    }
}

/// A page: the top-level key of the settings struct it shows, and its English title, translated under
/// `settingsPage.<id>`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PageInfo {
    /// The top-level key of the settings struct the page shows (`"interface"`).
    pub id: String,
    /// The English title; translated under `settingsPage.<id>`.
    pub title: String,
    pub(super) search_words: Vec<Word>,
    pub(super) settings: Vec<PageSetting>,
    pub(super) arrangement: PageArrangement,
    pub(super) columns: BTreeMap<String, GroupColumn>,
}

/// A setting that a custom page ([`SettingsDocument::custom_page`](super::SettingsDocument::custom_page)) draws itself,
/// as Search lists it. The page draws the setting inside [`setting_row`](super::super::setting_row) under the same key.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PageSetting {
    pub(super) key: String,
    pub(super) label: Word,
    pub(super) description: Option<Word>,
    pub(super) app: Option<String>,
}

impl PageSetting {
    /// The setting `key` (`"cursors.painting"`), with the label the page draws for it.
    pub fn new(key: impl Into<String>, label: Word) -> Self {
        Self { key: key.into(), label, description: None, app: None }
    }

    /// Sets what the setting does, which the results panel shows under the label.
    #[must_use]
    pub fn description(mut self, description: Word) -> Self {
        self.description = Some(description);
        self
    }

    /// Sets the app's name, which stands for `{app}` in the label and the description.
    #[must_use]
    pub fn app(mut self, name: impl Into<String>) -> Self {
        self.app = Some(name.into());
        self
    }
}

impl PageInfo {
    /// A page with the given id and English title.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            search_words: Vec::new(),
            settings: Vec::new(),
            arrangement: PageArrangement::default(),
            columns: BTreeMap::new(),
        }
    }

    /// Lays out this page's groups. By default they stack in the order of their first setting.
    #[must_use]
    pub fn arrangement(mut self, arrangement: PageArrangement) -> Self {
        self.arrangement = arrangement;
        self
    }

    /// Places a group on a two-column page by its English title or untitled group name, before translation.
    /// Other groups still go to the shorter column.
    #[must_use]
    pub fn group_column(mut self, group: impl Into<String>, column: GroupColumn) -> Self {
        self.columns.insert(group.into(), column);
        self
    }

    /// Additional labels and help text that should find this page in Search, including for a custom page.
    ///
    /// Search matches the English text and any translation. These words do not create settings rows.
    #[must_use]
    pub fn search_words(mut self, words: impl IntoIterator<Item = Word>) -> Self {
        self.search_words.extend(words);
        self
    }

    /// The settings a custom page draws, so Search offers each one by its label. The settings of any other page are its
    /// rows, and these are ignored there.
    #[must_use]
    pub fn settings(mut self, settings: impl IntoIterator<Item = PageSetting>) -> Self {
        self.settings.extend(settings);
        self
    }
}

impl From<StandardPage> for PageInfo {
    fn from(page: StandardPage) -> Self {
        page.info()
    }
}
