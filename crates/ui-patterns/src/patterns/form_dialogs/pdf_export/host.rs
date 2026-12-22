//! `PdfExportHost`: what an app adds to Save PDF. Its own rows, checks, disabled rows, Summary lines and fields.

use super::PdfSection;
use super::sections::{SIDES, enabled};
use super::summary::setting_paths;
use super::words::PdfExportWords;
use crate::contract::Entry;
use crate::dialog::FieldRefusal;
use crate::runtime::env::Label;
use craft_pdf::settings::{PdfSettings, ProfileCatalog, ProfileInclusion, SettingsError, SettingsWarning, Standard};
use egui::Ui;
use serde_json::{Map, Value};
use std::any::Any;

/// A part of the dialog whose rows an app can draw itself ([`PdfExportHost::replaces`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PdfExportPart {
    /// The Marks and Bleeds groups, which are all of the Marks section. Their settings stay: the app edits them from its
    /// rows, or disables them ([`PdfExportHost::disabled`]) when it keeps its own.
    Marks,
    /// General's Artboards group. The dialog's typed range then checks nothing, automation has none of the dialog's
    /// `artboards` and `range` fields, and the answer names every artboard: the app keeps its own range.
    Artboards,
}

/// How one entry of a select is offered ([`PdfExportHost::choice`]).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum PdfHostChoice {
    /// It can be picked.
    #[default]
    Offered,
    /// It is not in the list.
    Hidden,
    /// It is in the list, greyed, with the reason.
    Disabled(Label),
}

/// One of the app's own settings that differs from the preset: a line of the Summary.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PdfHostDifference {
    /// The section the setting's row stands in. The line starts with its name and stands after its other lines.
    pub section: PdfSection,
    /// The setting's label.
    pub label: Label,
    /// The setting's value.
    pub value: String,
}

impl PdfHostDifference {
    /// The setting `label` of `section`, which holds `value`.
    pub fn new(section: PdfSection, label: impl Into<Label>, value: impl Into<String>) -> Self {
        PdfHostDifference { section, label: label.into(), value: value.into() }
    }
}

/// What an app adds to [`PdfExportDialog`](super::PdfExportDialog) for settings that [`PdfSettings`] does not hold. The
/// implementing type holds those settings. By default the methods add nothing.
///
/// - **Rows.** `before`, `after` and `replacement` draw inside the shown section's field group. The rows stand and take
///   the focus in the order they are drawn. They share the section's ids with the dialog's own rows, so each row has an
///   id salt of its own. As every dialog body, they can run twice in a pass, first to measure: they change state only
///   when a control reports an edit, which none does while measuring.
/// - **Settings.** A row can edit the `settings` it is given. A `standard` it writes does not bring the version and the
///   other options the standard needs, as a pick in the Standard list does.
pub trait PdfExportHost {
    /// Draws the app's rows above the groups of `section`.
    fn before(&mut self, ui: &mut Ui, section: PdfSection, settings: &mut PdfSettings) {
        let _ = (ui, section, settings);
    }

    /// Draws the app's rows under the groups of `section`.
    fn after(&mut self, ui: &mut Ui, section: PdfSection, settings: &mut PdfSettings) {
        let _ = (ui, section, settings);
    }

    /// Whether the app draws `part` itself, with [`replacement`](Self::replacement), in place of the dialog's rows.
    fn replaces(&self, part: PdfExportPart) -> bool {
        let _ = part;
        false
    }

    /// Draws the app's rows in the place of `part`, while [`replaces`](Self::replaces) says so. The preset editor and
    /// [`PdfArtboards::ArtBounds`](super::PdfArtboards::ArtBounds) have no Artboards group, so nothing takes its place.
    fn replacement(&mut self, ui: &mut Ui, part: PdfExportPart, settings: &mut PdfSettings) {
        let _ = (ui, part, settings);
    }

    /// Why the dialog's own row for the setting at `path` takes no input under `settings`; `None` leaves the row to the
    /// dialog's rules. `path` names the setting as automation does (`"compatibility"`, `"marks.trim"`,
    /// `"security.openPassword"`). The row is greyed with the reason, and automation's write is refused. The four bleed
    /// sides are one row, so a reason for one greys all four; a password's reason also greys the check box that turns
    /// it on.
    fn disabled(&self, path: &str, settings: &PdfSettings) -> Option<Label> {
        let _ = (path, settings);
        None
    }

    /// Whether the dialog has a row for the setting at `path`, named as for [`disabled`](Self::disabled). A setting
    /// without one keeps its value, and is not in the Summary, in its warnings, in what marks the preset as modified or
    /// in automation's fields; automation's write to it is refused. A group with no row left is left out. The four
    /// bleed sides are one row, so all four go with one of them; a password goes with the check box that turns it on.
    fn shows(&self, path: &str) -> bool {
        let _ = path;
        true
    }

    /// How the entry `id` of the select for the setting at `path` is offered under `settings`. `id` is the value
    /// automation writes: `"2.0"` of `"compatibility"`, `"jpeg2000"` of `"compression.color.compression"`, `"default"`
    /// of an unset `"output.profiles"`, the thickness in points of `"marks.weight"`. In `"output.destination"`,
    /// `"output.outputIntent"` and `"flattenerPreset"` it is the name, empty for the first entry of the two profile
    /// lists. An entry the settings already hold stays in the list, and stays held, whatever the answer. Automation's
    /// write of an entry that is not [`Offered`](PdfHostChoice::Offered) is refused. A pick in the Standard list and a
    /// preset still bring the values they stand for.
    fn choice(&self, path: &str, id: &str, settings: &PdfSettings) -> PdfHostChoice {
        let _ = (path, id, settings);
        PdfHostChoice::Offered
    }

    /// The name of `standard` in the Standard list, the Summary and the messages, for an app that writes another
    /// edition of it; `None` keeps the dialog's.
    fn standard_label(&self, standard: Standard) -> Option<Label> {
        let _ = standard;
        None
    }

    /// Whether the dialog gives its own warning of the kind `id`, a [`SettingsWarning::id`] such as
    /// `"fontSubsetThreshold"`: in the Summary, in its text and beside the rows.
    fn shows_warning(&self, id: &str) -> bool {
        let _ = id;
        true
    }

    /// Why the settings, the app's own included, can't be saved. The reason shows under the sections with the dialog's
    /// own checks and keeps OK off, for a click and for automation.
    fn check(&self, settings: &PdfSettings) -> Option<Label> {
        let _ = settings;
        None
    }

    /// The preset `name` filled `settings`: the user or automation applied it, or Reset put it back. The app fills its
    /// own rows from it. The preset the dialog opens on is not reported, and neither is one the user saves: the app stores
    /// its own settings with it when it carries out [`PdfPresetEvent::Saved`](super::PdfPresetEvent::Saved).
    fn preset_applied(&mut self, name: &str, settings: &PdfSettings) {
        let _ = (name, settings);
    }

    /// The app's own settings that differ from `preset`, for the Summary. `preset` is the app's default preset in the
    /// preset editor, and `None` when the chosen preset is not listed, where the dialog compares with the default
    /// settings.
    fn differences(&self, preset: Option<&str>) -> Vec<PdfHostDifference> {
        let _ = preset;
        Vec::new()
    }

    /// Whether the app's own rows differ from `preset`: the preset row then marks it as modified, and Reset is on. By
    /// default, whether [`differences`](Self::differences) lists any.
    fn modified(&self, preset: &str) -> bool {
        !self.differences(Some(preset)).is_empty()
    }

    /// The app's own settings the Summary always shows, each a label and its value: after Standard, Compatibility and
    /// Encryption in the section, and first in the saved text.
    fn setting_lines(&self, settings: &PdfSettings) -> Vec<(Label, String)> {
        let _ = settings;
        Vec::new()
    }

    /// The app's own fields for automation, by name. A name the dialog lists itself (a setting, `section`, `preset`)
    /// stays the dialog's: the app's field of that name is not listed and gets no writes. A refusal of the held answer
    /// shows until a setting or one of these fields changes.
    fn fields(&self) -> Map<String, Value> {
        Map::new()
    }

    /// Sets the app's field `field`, one of [`fields`](Self::fields) or a dotted path into one, as an edit of its row
    /// would. A refusal is worded by [`FieldRefusal`]; the dialog then drops what the call wrote to `settings`.
    fn set_field(&mut self, field: &str, value: Value, settings: &mut PdfSettings) -> Result<(), String> {
        let _ = (value, settings);
        Err(FieldRefusal::Unknown.message(field))
    }
}

/// The host of a dialog the app gave none.
pub(super) struct NoHost;

impl PdfExportHost for NoHost {}

/// The host a hosted dialog owns, which its app reads back by type.
pub(super) trait OwnedHost: PdfExportHost + Any + Send {}

impl<H: PdfExportHost + Any + Send> OwnedHost for H {}

/// What the host adds to the Summary.
#[derive(Default)]
pub(super) struct HostLines {
    pub settings: Vec<(Label, String)>,
    pub differences: Vec<PdfHostDifference>,
}

impl HostLines {
    /// The lines of `host` for `settings` against `preset`.
    pub(super) fn of(host: &dyn PdfExportHost, settings: &PdfSettings, preset: Option<&str>) -> Self {
        HostLines { settings: host.setting_lines(settings), differences: host.differences(preset) }
    }
}

/// What an app turned on in the dialog's own rows.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Offers {
    /// The flattener select has a None row.
    pub flattener_none: bool,
    /// The flattener select takes input at every PDF version.
    pub flattener_always: bool,
    /// Profile inclusion offers all RGB and tagged CMYK profiles.
    pub rgb_and_tagged_cmyk: bool,
}

/// Whether a row is there, whether it takes input and, when the host turned it off, why.
#[derive(Clone, Debug)]
pub(super) struct RowState {
    pub shown: bool,
    pub enabled: bool,
    pub reason: Option<Label>,
}

impl From<bool> for RowState {
    fn from(enabled: bool) -> Self {
        RowState { shown: true, enabled, reason: None }
    }
}

/// What the dialog's own rows offer for `settings`: its rules, what the app turned on and what the host says. The drawn
/// rows, the Summary and automation all ask it.
pub(super) struct HostGate<'a> {
    host: &'a dyn PdfExportHost,
    settings: PdfSettings,
    offers: Offers,
}

impl<'a> HostGate<'a> {
    pub(super) fn new(host: &'a dyn PdfExportHost, settings: &PdfSettings, offers: Offers) -> Self {
        HostGate { host, settings: settings.clone(), offers }
    }

    /// Whether the setting at `path` has a row.
    pub(super) fn shows(&self, path: &str) -> bool {
        if SIDES.contains(&path) { SIDES.iter().all(|side| self.host.shows(side)) } else { self.host.shows(path) }
    }

    /// Whether any setting of `paths` has a row, so their group is there.
    pub(super) fn shows_any(&self, paths: &[&str]) -> bool {
        paths.iter().any(|path| self.shows(path))
    }

    /// The settings without a row, passwords apart.
    pub(super) fn hidden(&self) -> Vec<&'static str> {
        setting_paths().into_iter().filter(|path| !self.shows(path)).collect()
    }

    /// Whether the dialog's own rules let the setting at `path` change.
    pub(super) fn rule(&self, path: &str) -> bool {
        enabled(&self.settings, path) || (path == "flattenerPreset" && self.offers.flattener_always)
    }

    /// Whether the host leaves out or disables the row for the setting at `path`.
    pub(super) fn refuses(&self, path: &str) -> bool {
        !self.shows(path) || self.host.disabled(path, &self.settings).is_some()
    }

    /// Whether the row for the setting at `path` takes input.
    pub(super) fn takes(&self, path: &str) -> bool {
        self.rule(path) && !self.refuses(path)
    }

    /// The state of the row for the setting at `path`, which the dialog's own rules leave `enabled`.
    pub(super) fn row(&self, path: &str, enabled: bool) -> RowState {
        let reason = self.host.disabled(path, &self.settings);
        RowState { shown: self.shows(path), enabled: enabled && reason.is_none(), reason }
    }

    /// [`row`](Self::row) for a row that is a select.
    pub(super) fn select(&self, path: impl Into<String>, enabled: bool) -> SelectRow<'_> {
        let path = path.into();
        SelectRow { state: self.row(&path, enabled), gate: self, path }
    }

    /// How the entry `id` of the select for the setting at `path` is offered.
    pub(super) fn choice(&self, path: &str, id: &str) -> PdfHostChoice {
        if path == "output.profiles" && id == ProfileInclusion::RgbAndTaggedCmyk.id() && !self.offers.rgb_and_tagged_cmyk {
            return PdfHostChoice::Hidden;
        }
        self.host.choice(path, id, &self.settings)
    }

    /// The name of `standard`.
    pub(super) fn standard_label(&self, words: &PdfExportWords, standard: Standard) -> Label {
        self.host.standard_label(standard).unwrap_or_else(|| words.choice("standard", standard.id(), standard.label()))
    }

    /// `error` with the settings' standard under the host's name for it.
    pub(super) fn named_error(&self, error: &SettingsError) -> SettingsError {
        let mut error = error.clone();
        let standard = self.settings.standard;
        if let Some(label) = self.host.standard_label(standard) {
            error.message = error.message.replace(standard.label(), label.as_str());
            for (_, value) in error.values.iter_mut().filter(|(key, _)| *key == "standard") {
                label.as_str().clone_into(value);
            }
        }
        error
    }

    /// The warnings of `settings`, which can be later ones than the gate's, against `catalog`: without the kinds the
    /// host leaves out and those only a setting without a row gives.
    pub(super) fn warnings(&self, settings: &PdfSettings, catalog: &dyn ProfileCatalog) -> Vec<SettingsWarning> {
        // The file is written at the settings' standard and version, with or without a row for them.
        let shown = self.without_hidden(settings, &["standard", "compatibility"]);
        shown.warnings(catalog).into_iter().filter(|warning| self.host.shows_warning(warning.id)).collect()
    }

    /// `settings` with the default in place of each setting without a row that `keep` does not name.
    pub(super) fn without_hidden(&self, settings: &PdfSettings, keep: &[&str]) -> PdfSettings {
        let hidden: Vec<&str> = self.hidden().into_iter().filter(|path| !keep.contains(path)).collect();
        if hidden.is_empty() {
            return settings.clone();
        }
        let replaced = || -> Option<PdfSettings> {
            let mut fields = serde_json::to_value(settings).ok()?;
            let defaults = serde_json::to_value(PdfSettings::default()).ok()?;
            for path in &hidden {
                let at = pointer(path);
                *fields.pointer_mut(&at)? = defaults.pointer(&at)?.clone();
            }
            serde_json::from_value(fields).ok()
        };
        let Some(mut shown) = replaced() else { return settings.clone() };
        // The passwords never go through JSON.
        shown.security.open_password.clone_from(&settings.security.open_password);
        shown.security.permissions_password.clone_from(&settings.security.permissions_password);
        shown
    }
}

/// The JSON pointer of the setting at `path`.
pub(super) fn pointer(path: &str) -> String {
    format!("/{}", path.replace('.', "/"))
}

/// A row that is a select: its state, and how its entries are offered.
pub(super) struct SelectRow<'a> {
    pub state: RowState,
    gate: &'a HostGate<'a>,
    path: String,
}

impl SelectRow<'_> {
    /// The list of `entries` (id, value and label) while the setting holds `held`, whose entry is always in it.
    pub(super) fn entries<I: AsRef<str>, T: PartialEq>(&self, entries: impl IntoIterator<Item = (I, T, Label)>, held: &T) -> Vec<Entry<T>> {
        let offered = |(id, value, label): (I, T, Label)| match self.gate.choice(&self.path, id.as_ref()) {
            PdfHostChoice::Offered => Some(Entry::new(value, label)),
            PdfHostChoice::Hidden => (value == *held).then(|| Entry::new(value, label)),
            PdfHostChoice::Disabled(reason) => Some(Entry::new(value, label).disabled_reason(reason)),
        };
        entries.into_iter().filter_map(offered).collect()
    }
}
