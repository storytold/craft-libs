//! `PdfExportHost`: what an app adds to Save PDF. Its own rows, checks, disabled rows, Summary lines and fields.

use super::PdfSection;
use crate::dialog::FieldRefusal;
use crate::runtime::env::Label;
use craft_pdf::settings::PdfSettings;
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

/// Whether a row takes input and, when the host turned it off, why.
#[derive(Clone, Debug)]
pub(super) struct RowState {
    pub enabled: bool,
    pub reason: Option<Label>,
}

impl From<bool> for RowState {
    fn from(enabled: bool) -> Self {
        RowState { enabled, reason: None }
    }
}

/// The host's say over the dialog's own rows, for the settings a section starts the pass with.
pub(super) struct HostGate<'a> {
    host: &'a dyn PdfExportHost,
    settings: PdfSettings,
}

impl<'a> HostGate<'a> {
    pub(super) fn new(host: &'a dyn PdfExportHost, settings: &PdfSettings) -> Self {
        HostGate { host, settings: settings.clone() }
    }

    /// The state of the row for the setting at `path`, which the dialog's own rules leave `enabled`.
    pub(super) fn row(&self, path: &str, enabled: bool) -> RowState {
        let reason = self.host.disabled(path, &self.settings);
        RowState { enabled: enabled && reason.is_none(), reason }
    }
}
