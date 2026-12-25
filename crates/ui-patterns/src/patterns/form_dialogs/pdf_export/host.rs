//! `PdfExportHost`: what an app adds to Save PDF. Its own rows, checks, disabled rows and Summary lines.

use super::PdfSection;
use super::summary::setting_paths;
use crate::runtime::env::Label;
use crate::runtime::focus;
use craft_pdf::settings::PdfSettings;
use egui::Ui;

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

/// One of the app's own settings the Summary always shows.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PdfHostSetting {
    /// The setting's label.
    pub label: Label,
    /// The setting's value.
    pub value: String,
}

impl PdfHostSetting {
    /// The setting `label`, which holds `value`.
    pub fn new(label: impl Into<Label>, value: impl Into<String>) -> Self {
        PdfHostSetting { label: label.into(), value: value.into() }
    }
}

/// What an app adds to [`PdfExportDialog`](super::PdfExportDialog) for settings that [`PdfSettings`] does not hold. The
/// implementing type holds those settings. By default the methods add nothing.
///
/// - **Rows.** `before`, `after` and `replacement` draw inside the shown section's field group. The rows stand and take
///   the focus in the order they are drawn. They share the section's ids with the dialog's own rows, so each row has an
///   id salt of its own. As every dialog body, they can run twice in a pass, first to measure: they change state only
///   when a control reports an edit, which none does while measuring.
/// - **Paths.** `replaces`, `shows` and `disabled` are asked about settings, by the path automation names them with
///   (`"standard"`, `"output.profiles"`), and about the groups that `replaces` and `shows` name. They must give the default
///   answer for a path they don't know. The four bleed sides are one row, `"bleed.top"`.
/// - **Settings.** A row can edit the `settings` it is given. A `standard` it writes brings the version and the other
///   options the standard needs only from the replacement of the Standard row.
/// - **Automation.** [`HostedPdfExport`](super::HostedPdfExport) takes no host: an app with one opens the dialog itself and
///   gives it automation fields of its own. [`summary_text`](super::summary_text) has none of the app's lines.
pub trait PdfExportHost {
    /// Draws the app's rows above the groups of `section`. In the Summary they stand above Save Summary…, so rows whose
    /// height changes there move that button, also while it is held down.
    fn before(&mut self, ui: &mut Ui, section: PdfSection, settings: &mut PdfSettings) {
        let _ = (ui, section, settings);
    }

    /// Draws the app's rows under the groups of `section`.
    fn after(&mut self, ui: &mut Ui, section: PdfSection, settings: &mut PdfSettings) {
        let _ = (ui, section, settings);
    }

    /// Whether the app draws the row at `path` itself, with [`replacement`](Self::replacement), in place of the dialog's.
    /// `path` is a setting, or a group: `"marks"` for the whole Marks section, `"artboards"` for General's artboards. Only
    /// the drawing changes: the setting stays the dialog's in the Summary and the checks, unless [`shows`](Self::shows)
    /// leaves it out too. `"artboards"` is left out with its row, as no other row could correct the range.
    ///
    /// A password's row is its check box and its field. The Custom… button and the note belong to `"flattenerPreset"`.
    fn replaces(&self, path: &str) -> bool {
        let _ = path;
        false
    }

    /// Draws the app's rows in the place of the one at `path`, while [`replaces`](Self::replaces) says so. After a
    /// change of `settings.standard` in the place of `"standard"`, the dialog sets what the standard needs, as after a
    /// pick in its own list. The preset editor and [`PdfArtboards::ArtBounds`](super::PdfArtboards::ArtBounds) have no
    /// Artboards group, so nothing takes its place. A password written here turns the rows that need one on or off in the
    /// next pass.
    fn replacement(&mut self, ui: &mut Ui, path: &str, settings: &mut PdfSettings) {
        let _ = (ui, path, settings);
    }

    /// Whether the setting at `path`, named as for [`replaces`](Self::replaces), is the dialog's. One it leaves out has no
    /// row, but for the app's own [`replacement`](Self::replacement), and is not in the Summary. It keeps the app's value when
    /// a preset is applied and at Reset, changes no setting the dialog shows, and never marks the preset as modified.
    ///
    /// A standard is the one exception. It sets the version, editing data, PDF layers, profiles and passwords to what its
    /// files can have:
    ///
    /// - A standard that a preset or the Standard row brings does so for the ones left out too. They keep that value, also
    ///   when a preset without a standard follows, so an app that wants its own back writes it after
    ///   [`preset_applied`](Self::preset_applied).
    /// - `"standard"` itself, left out and other than the preset's, does so for the ones the dialog shows when the preset is
    ///   applied. The preset is compared with what it sets then, so that doesn't mark it as modified.
    ///
    /// A group with no row left is left out, and Encryption in the Summary with both passwords. A section stays in the list
    /// without any row, as the app can draw its own there. Leaving out `"marks"` leaves out every setting of marks and
    /// bleeds. The parts beside the settings:
    ///
    /// - `"artboards"`: without it the typed range checks nothing and the answer names every artboard.
    /// - `"preset.manage"`: New, Rename and Delete in the preset row, and the "(built-in)" after a preset's name.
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
    /// dialog's rules. The row is greyed with the reason. The value the setting has stays in effect, and a preset can still
    /// set it, so [`check`](Self::check) should refuse one the app can't write. It is asked about rows and about `"artboards"`,
    /// not about the other groups. A range the app opens the dialog on is still checked while `"artboards"` is disabled, so it
    /// has to be one that reads.
    fn disabled(&self, path: &str, settings: &PdfSettings) -> Option<Label> {
        let _ = (path, settings);
        None
    }

    /// Why the settings, the app's own included, can't be saved. The reason shows under the sections with the dialog's
    /// own checks and keeps OK off.
    fn check(&self, settings: &PdfSettings) -> Option<Label> {
        let _ = settings;
        None
    }

    /// The path of the dialog's row to focus: the setting the app wants corrected after it refused OK. A password's field
    /// gets the focus while it takes input; otherwise the row's first control does, unless the focus is in the row already.
    /// In a row [`disabled`](Self::disabled) gives a reason for, that control shows the reason.
    /// The focus stays where it is while the row isn't shown or nothing in it takes the focus, and for the artboards, the
    /// bleed sides, the flattener preset and the app's own rows.
    ///
    /// The app names the row for one pass, with its section shown, and then returns `None`: every pass that names it takes
    /// the focus back from outside the row, so while the name stays the user can't leave the row by Tab or a click.
    fn focus_row(&self) -> Option<&str> {
        None
    }

    /// The preset `name` filled `settings`: the user picked it, or Reset put it back. The app fills its own rows from it.
    /// The preset the dialog opens on is not reported, and neither is one the user saves: the app stores its own settings
    /// with it when it carries out [`PdfPresetEvent::Saved`](super::PdfPresetEvent::Saved).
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

    /// The app's own settings the Summary always shows: after Standard, Compatibility and Encryption in the section, and
    /// first in the saved text.
    fn setting_lines(&self, settings: &PdfSettings) -> Vec<PdfHostSetting> {
        let _ = settings;
        Vec::new()
    }
}

/// The host of a dialog the app gave none.
pub(super) struct NoHost;

impl PdfExportHost for NoHost {}

/// What the host adds to the Summary.
#[derive(Default)]
pub(super) struct HostLines {
    pub settings: Vec<PdfHostSetting>,
    pub differences: Vec<PdfHostDifference>,
}

impl HostLines {
    /// The lines of `host` for `settings` against `preset`.
    pub(super) fn of(host: &dyn PdfExportHost, settings: &PdfSettings, preset: Option<&str>) -> Self {
        HostLines { settings: host.setting_lines(settings), differences: host.differences(preset) }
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

/// The settings of the four bleed sides, which one row edits.
const SIDES: [&str; 4] = ["bleed.top", "bleed.bottom", "bleed.left", "bleed.right"];

/// The settings of the two passwords, which are never serialised.
const OPEN_PASSWORD: &str = "security.openPassword";
const PERMISSIONS_PASSWORD: &str = "security.permissionsPassword";

/// The path of the row that edits the setting at `path`.
fn row_of(path: &str) -> &str {
    if SIDES.contains(&path) { "bleed.top" } else { path }
}

/// Whether the setting at `path` is the dialog's. Artboards the app draws are not: the dialog has no row for its range.
pub(super) fn shows(host: &dyn PdfExportHost, path: &str) -> bool {
    let of_marks = path.starts_with("marks.") || path.starts_with("bleed.");
    let own_artboards = path == "artboards" && host.replaces(path);
    host.shows(row_of(path)) && (!of_marks || host.shows("marks")) && !own_artboards
}

/// The state of the row at `path`, which the dialog's rules leave `enabled`; `None` for one the app draws or leaves out.
pub(super) fn own_state(host: &dyn PdfExportHost, path: &str, enabled: bool, settings: &PdfSettings) -> Option<RowState> {
    if host.replaces(path) || !shows(host, path) {
        return None;
    }
    let reason = host.disabled(path, settings);
    Some(RowState { enabled: enabled && reason.is_none(), reason })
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
    let focused = host.focus_row() == Some(path);
    if let Some(state) = drawn(host, ui, path, enabled, work) {
        focusing(ui, focused, |ui| draw(ui, work, state));
    }
}

/// Draws `draw` and, while `on`, focuses its first stop unless the focus is in it.
pub(super) fn focusing(ui: &mut Ui, on: bool, draw: impl FnOnce(&mut Ui)) {
    if !on {
        return draw(ui);
    }
    let ctx = ui.ctx().clone();
    let ((), stops) = focus::stops_in(&ctx, || draw(ui));
    if let Some(first) = stops.first.filter(|_| !stops.focused) {
        focus::request(&ctx, first);
    }
}

/// The settings the app leaves out.
pub(super) fn hidden(host: &dyn PdfExportHost) -> Vec<&'static str> {
    setting_paths().into_iter().chain([OPEN_PASSWORD, PERMISSIONS_PASSWORD]).filter(|path| !shows(host, path)).collect()
}

/// `settings` with the ones at the `hidden` paths as `held` has them.
pub(super) fn keep_hidden(hidden: &[&str], held: &PdfSettings, mut settings: PdfSettings) -> PdfSettings {
    for path in hidden {
        copy_setting(path, held, &mut settings);
    }
    settings
}

/// Defines `copy_setting` over the settings by their paths. Field by field and not through JSON, which has no NaN and
/// never holds a password.
macro_rules! copy_setting {
    ($($path:pat => $($field:ident).+,)+) => {
        /// Gives the setting at `path` in `to` the value it has in `from`.
        fn copy_setting(path: &str, from: &PdfSettings, to: &mut PdfSettings) {
            match path {
                $($path => to.$($field).+.clone_from(&from.$($field).+),)+
                _ => {}
            }
        }
    };
}

copy_setting! {
    "standard" => standard,
    "compatibility" => compatibility,
    "preserveEditing" => preserve_editing,
    "thumbnails" => thumbnails,
    "fastWebView" => fast_web_view,
    "viewAfterSaving" => view_after_saving,
    "createLayers" => create_layers,
    "includeNonPrinting" => include_non_printing,
    "longPagesInPoints" => long_pages_in_points,
    "flattenerPreset" => flattener_preset,
    "compression.color.downsample" => compression.color.downsample,
    "compression.color.ppi" => compression.color.ppi,
    "compression.color.abovePpi" => compression.color.above_ppi,
    "compression.color.compression" => compression.color.compression,
    "compression.color.quality" => compression.color.quality,
    "compression.gray.downsample" => compression.gray.downsample,
    "compression.gray.ppi" => compression.gray.ppi,
    "compression.gray.abovePpi" => compression.gray.above_ppi,
    "compression.gray.compression" => compression.gray.compression,
    "compression.gray.quality" => compression.gray.quality,
    "compression.mono.downsample" => compression.mono.downsample,
    "compression.mono.ppi" => compression.mono.ppi,
    "compression.mono.abovePpi" => compression.mono.above_ppi,
    "compression.mono.compression" => compression.mono.compression,
    "compression.compressText" => compression.compress_text,
    "marks.trim" => marks.trim,
    "marks.registration" => marks.registration,
    "marks.colorBars" => marks.color_bars,
    "marks.pageInfo" => marks.page_info,
    "marks.kind" => marks.kind,
    "marks.weight" => marks.weight,
    "marks.offset" => marks.offset,
    "bleed.useDocument" => bleed.use_document,
    "bleed.top" => bleed.top,
    "bleed.bottom" => bleed.bottom,
    "bleed.left" => bleed.left,
    "bleed.right" => bleed.right,
    "output.conversion" => output.conversion,
    "output.destination" => output.destination,
    "output.profiles" => output.profiles,
    "output.outputIntent" => output.output_intent,
    "output.outputCondition" => output.output_condition,
    "output.outputConditionId" => output.output_condition_id,
    "output.registry" => output.registry,
    "output.trapped" => output.trapped,
    "advanced.fontSubsetPercent" => advanced.font_subset_percent,
    "advanced.outlineText" => advanced.outline_text,
    "advanced.overprint" => advanced.overprint,
    "security.printing" => security.printing,
    "security.changes" => security.changes,
    "security.copy" => security.copy,
    "security.screenReader" => security.screen_reader,
    "security.plaintextMetadata" => security.plaintext_metadata,
    OPEN_PASSWORD => security.open_password,
    PERMISSIONS_PASSWORD => security.permissions_password,
}
