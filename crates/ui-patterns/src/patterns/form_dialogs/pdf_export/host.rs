//! `PdfExportHost`: what an app adds to Save PDF. Its own rows, checks, disabled rows, Summary lines and fields.

use super::PdfSection;
use super::sections::{SIDES, enabled};
use super::summary::setting_paths;
use crate::dialog::FieldRefusal;
use crate::runtime::env::Label;
use craft_pdf::settings::PdfSettings;
use egui::Ui;
use serde_json::{Map, Value};
use std::any::Any;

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
/// - **Settings.** A row can edit the `settings` it is given. A `standard` it writes brings the version and the other
///   options the standard needs only from the replacement of the Standard row.
pub trait PdfExportHost {
    /// Draws the app's rows above the groups of `section`.
    fn before(&mut self, ui: &mut Ui, section: PdfSection, settings: &mut PdfSettings) {
        let _ = (ui, section, settings);
    }

    /// Draws the app's rows under the groups of `section`.
    fn after(&mut self, ui: &mut Ui, section: PdfSection, settings: &mut PdfSettings) {
        let _ = (ui, section, settings);
    }

    /// Whether the app draws the row at `path` itself, with [`replacement`](Self::replacement), in place of the dialog's.
    /// `path` is a setting as automation names it (`"standard"`, `"output.profiles"`, `"flattenerPreset"`), or a group:
    /// `"marks"` for the whole Marks section, `"artboards"` for General's artboards. Only the drawing changes: the
    /// setting stays the dialog's in automation, the Summary and the checks, unless [`shows`](Self::shows) leaves it out
    /// too. The app can then bring its own field and Summary lines.
    ///
    /// The four bleed sides are one row, `"bleed.top"`. A password's row is its check box and its field. The Custom…
    /// button and the note belong to `"flattenerPreset"`.
    fn replaces(&self, path: &str) -> bool {
        let _ = path;
        false
    }

    /// Draws the app's rows in the place of the one at `path`, while [`replaces`](Self::replaces) says so. After a
    /// change of `settings.standard` in the place of `"standard"`, the dialog sets what the standard needs, as after a
    /// pick in its own list. The preset editor and [`PdfArtboards::ArtBounds`](super::PdfArtboards::ArtBounds) have no
    /// Artboards group, so nothing takes its place.
    fn replacement(&mut self, ui: &mut Ui, path: &str, settings: &mut PdfSettings) {
        let _ = (ui, path, settings);
    }

    /// Whether the setting at `path`, named as for [`replaces`](Self::replaces), is the dialog's. One it leaves out keeps
    /// its value and has no row, but for the app's own [`replacement`](Self::replacement). It is not in automation's
    /// fields, whose writes to it are refused, not in the Summary, and doesn't mark the preset as modified. A group with
    /// no row left is left out. Leaving out `"marks"` leaves out every setting of marks and bleeds. The parts beside the
    /// settings:
    ///
    /// - `"artboards"`: without it automation has no `artboards` and `range` fields, the typed range checks nothing and
    ///   the answer names every artboard.
    /// - `"preset.manage"`: New, Rename and Delete in the preset row.
    fn shows(&self, path: &str) -> bool {
        let _ = path;
        true
    }

    /// Whether the dialog gives its own warning of the kind `id` in the Summary, in its text and beside the passwords.
    /// `id` is a [`SettingsWarning::id`](craft_pdf::settings::SettingsWarning::id), such as `"fontSubsetThreshold"`.
    fn shows_warning(&self, id: &str) -> bool {
        let _ = id;
        true
    }

    /// Why the dialog's own row for the setting at `path` takes no input under `settings`; `None` leaves the row to the
    /// dialog's rules. The row is greyed with the reason, and automation's write to the
    /// setting is refused.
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

/// What the host adds to the Summary and leaves out of it.
#[derive(Default)]
pub(super) struct HostLines {
    pub settings: Vec<(Label, String)>,
    pub differences: Vec<PdfHostDifference>,
    /// The dialog's settings it leaves out.
    pub hidden: Vec<&'static str>,
}

impl HostLines {
    /// The lines of `host` for `settings` against `preset`.
    pub(super) fn of(host: &dyn PdfExportHost, settings: &PdfSettings, preset: Option<&str>) -> Self {
        HostLines { settings: host.setting_lines(settings), differences: host.differences(preset), hidden: hidden(host) }
    }
}

/// The state of one of the dialog's own rows: whether it takes input and, when the app turned it off, why.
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

impl RowState {
    /// The state of a control of the row that also needs `on`.
    pub(super) fn only_if(self, on: bool) -> Self {
        RowState { enabled: self.enabled && on, ..self }
    }
}

/// The path of the row that edits the setting at `path`.
fn row_of(path: &str) -> &str {
    if SIDES.contains(&path) { "bleed.top" } else { path }
}

/// Whether the setting at `path` is the dialog's.
pub(super) fn shows(host: &dyn PdfExportHost, path: &str) -> bool {
    let of_marks = path.starts_with("marks.") || path.starts_with("bleed.");
    host.shows(row_of(path)) && (!of_marks || host.shows("marks"))
}

/// The state of the dialog's row at `path`, which its own rules leave `enabled`.
fn state(host: &dyn PdfExportHost, path: &str, enabled: bool, settings: &PdfSettings) -> RowState {
    let reason = host.disabled(row_of(path), settings);
    RowState { enabled: enabled && reason.is_none(), reason }
}

/// The state of the row at `path` when the dialog draws it; `None` for one the app draws or leaves out.
pub(super) fn own_state(host: &dyn PdfExportHost, path: &str, enabled: bool, settings: &PdfSettings) -> Option<RowState> {
    (!host.replaces(row_of(path)) && shows(host, path)).then(|| state(host, path, enabled, settings))
}

/// Whether the app leaves out or disables the setting at `path`.
pub(super) fn refuses(host: &dyn PdfExportHost, path: &str, settings: &PdfSettings) -> bool {
    !shows(host, path) || host.disabled(row_of(path), settings).is_some()
}

/// Whether the setting at `path` takes a write: by the dialog's own rules and the app's.
pub(super) fn takes(host: &dyn PdfExportHost, path: &str, settings: &PdfSettings) -> bool {
    enabled(settings, path) && !refuses(host, path, settings)
}

/// Whether anything stands in the place of a row of `paths`, the dialog's or the app's.
pub(super) fn draws_any(host: &dyn PdfExportHost, paths: &[impl AsRef<str>]) -> bool {
    paths.iter().any(|path| host.replaces(row_of(path.as_ref())) || shows(host, path.as_ref()))
}

/// The state the dialog draws its row at `path` in, which its own rules leave `enabled`. `None` when it draws none; the
/// app's replacement is then drawn.
pub(super) fn drawn(host: &mut dyn PdfExportHost, ui: &mut Ui, path: &str, enabled: bool, work: &mut PdfSettings) -> Option<RowState> {
    if host.replaces(path) {
        host.replacement(ui, path, work);
        return None;
    }
    own_state(host, path, enabled, work)
}

/// The dialog's row at `path`, drawn by `draw` in its [state](drawn), or the app's in its place.
pub(super) fn row(
    host: &mut dyn PdfExportHost,
    ui: &mut Ui,
    path: &str,
    enabled: bool,
    work: &mut PdfSettings,
    draw: impl FnOnce(&mut Ui, &mut PdfSettings, RowState),
) {
    if let Some(state) = drawn(host, ui, path, enabled, work) {
        draw(ui, work, state);
    }
}

/// The settings the app leaves out, passwords apart.
pub(super) fn hidden(host: &dyn PdfExportHost) -> Vec<&'static str> {
    setting_paths().into_iter().filter(|path| !shows(host, path)).collect()
}
