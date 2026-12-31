//! A family's details, in a pane beside the list or in a dialog: its every style in its own face, its facts and
//! languages, and installing or removing it whole or a style at a time.
//!
//! With a preview service, the styles not installed draw with its subsets: a static file's own, and one subset of each
//! variable file with every axis kept, drawn at each named instance and at the values of the file's axis sliders. The
//! axis values go with the text drawn, not with the face registered, so the sliders never register the face again.

pub(crate) mod hero;
pub(crate) mod rows;
#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use craft_behavior::ColumnWidth;
use craft_host::Host;
use craft_theme::variant::{Emphasis, Tone};
use craft_ui::buttons::{Button, ButtonOutput, Link, SplitButton};
use craft_ui::contract::overlay::Outside;
use craft_ui::contract::{
    Bind, CollectionEvent, Entry, Gap, LeastWidth, NoValue, Outcome, Politeness, Props as _, RowAlign, Show as _, ShowCollection as _,
    ShowContainer as _, Sizing, clicked,
};
use craft_ui::dialog::Dialog;
use craft_ui::display::{Badge, Divider, Progress, Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::notices::{Notice, NoticeAction};
use craft_ui::primitives::Wrap;
use craft_ui::runtime::access::announce;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{self, FocusTarget, Initial};
use craft_ui::sections::Section;
use craft_ui::style::{TypeRole, Variant};
use craft_ui::text::TextField;
use egui::{Id, Response, Ui};

use self::hero::SampleWell;
pub use self::hero::SampleWellStyle;
use self::rows::{Action, Lines, Pressed, StyleKey, StyleLine, StyleList, StyleRow};
pub use self::rows::{FontStyleListStyle, FontStyleRowStyle};
use crate::axes::{AxisSliders, AxisValues, FontAxis, OpticalSize, read_axes, shown_axes};
use crate::index::{Family, FontFile, Index, script_name, source_label};
use crate::installed::same_family_name;
use crate::panel::app::{
    Detail, Failure, FontsPanel, FontsPanelWords, Pending, Retry, SystemFontIssue, family_key, regular, source_name, style_name,
};
use crate::panel::browse::FontsBrowseWords;
use crate::panel::faces::Owner;
use crate::panel::installs::StoreKey;
use crate::panel::jobs::{Kind, Running};
use crate::panel::legal::{Legal, legal_key};
use crate::panel::specimen::{FontSample, HeldFace};
use crate::panel::subsets::{PreviewText, SubsetFont};
use crate::store::LegalText;
use crate::{FaceInfo, Source};

/// The size of the letters at the head of the details.
const HERO_POINTS: f32 = 96.0;
/// The letters at the head of the pane and of the dialog.
const HERO_PANE: &str = "Aa";
const HERO_DIALOG: &str = "Aa Gg";
/// How many characters of the sample stand in for letters the preview subset doesn't have.
const HERO_CHARS: usize = 2;
/// The most languages the sheet lists; the rest are counted.
const LANGUAGES_SHOWN: usize = 60;

/// The most lines of a licence or NOTICE text in view; the rest scrolls.
const LEGAL_LINES: usize = 10;
/// The lines its box has for a shorter text: the least of a multi-line field.
const LEGAL_LEAST_LINES: usize = 2;

/// The sheet's sliders show the face's optical sizes, which its samples are drawn at.
const OPTICAL_SIZE: OpticalSize = OpticalSize::Slider;

/// The name and designer, and the install control at the end of them, in the dialog.
const HEAD_COLUMNS: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::Content];

craft_ui::words! {
    /// The details sheet's words, English by default.
    #[non_exhaustive]
    pub struct DetailsWords {
        title: "fontDetails.title" = "Font Details";
        /// The pane while no font is selected.
        nothing_selected: "fontDetails.nothingSelected" = "Select a font to see its styles.";
        /// `{designer}`.
        designed_by: template "fontDetails.designedBy" = "Designed by {designer}";
        installing: "fontDetails.installing" = "Installing";
        removing: "fontDetails.removing" = "Removing";
        downloading: "fontDetails.downloading" = "Downloading";
        updating_system_fonts: "fontDetails.updatingSystemFonts" = "Updating system fonts";
        installed: "fontDetails.installed" = "Installed";
        installed_on_system: "fontDetails.installedOnSystem" = "Installed on this system";
        install_all: "fontDetails.installAll" = "Install All";
        install_all_options: "fontDetails.installAllOptions" = "More Install All options";
        install_all_apps: "fontDetails.installAllApps" = "Install for All Apps";
        install_craft_apps: "fontDetails.installCraftApps" = "Install for Craft Apps Only";
        /// `{reason}`.
        only_craft_apps: template "fontDetails.onlyCraftApps" = "Only in Craft apps: {reason}";
        available_to_all: "fontDetails.availableToAll" = "Available to all apps";
        styles_not_copied: "fontDetails.stylesNotCopied" = "Some styles haven't been copied to your system's fonts folder yet";
        kept_in_craft_apps: "fontDetails.keptInCraftApps" = "Kept in Craft apps only";
        make_available: "fontDetails.makeAvailable" = "Make available to all apps";
        keep_in_craft_apps: "fontDetails.keepInCraftApps" = "Keep in Craft apps only";
        /// `{error}`.
        copy_failed: template "fontDetails.copyFailed" = "Couldn't copy to your system's fonts folder: {error}";
        /// `{error}`.
        withdrawal_failed: template "fontDetails.withdrawalFailed" = "Couldn't remove copies from your system's fonts folder: {error}";
        /// `{error}`.
        choice_failed: template "fontDetails.choiceFailed" = "Couldn't save where this family should be available: {error}";
        /// `{file}` and `{name}`.
        copy_name_taken: template "fontDetails.copyNameTaken" = "Not copied to your system's fonts folder: {file} already has the font name {name}";
        /// `{file}`.
        copy_in_the_way: template "fontDetails.copyInTheWay" = "Not copied to your system's fonts folder: {file} is in the way";
        /// `{files}`.
        copies_left_in_place: template "fontDetails.copiesLeftInPlace" = "Left in your system's fonts folder because the copies changed: {files}";
        remove_all: "fontDetails.removeAll" = "Remove All";
        preview: "fontDetails.preview" = "Preview";
        apply: "fontDetails.apply" = "Apply";
        cancel: "fontDetails.cancel" = "Cancel";
        /// The header's Cancel, to a screen reader.
        cancel_download: "fontDetails.cancelDownload" = "Cancel the download";
        copyright: "fontDetails.copyright" = "Copyright";
        /// `{url}`.
        upstream: template "fontDetails.upstream" = "Upstream: {url}";
        show_licence: "fontDetails.showLicence" = "Show License Text";
        show_notice: "fontDetails.showNotice" = "Show Notice";
        licence_text: "fontDetails.licenceText" = "License text";
        notice_text: "fontDetails.noticeText" = "Notice";
        loading_text: "fontDetails.loadingText" = "Loading…";
        /// The style of a variable file that names no instances.
        default_style: "fontDetails.defaultStyle" = "Default";
        /// `{style}`.
        install_style: template "fontDetails.installStyle" = "Install {style}";
        /// `{style}`.
        remove_style: template "fontDetails.removeStyle" = "Remove {style}";
        /// `{style}`.
        apply_style: template "fontDetails.applyStyle" = "Apply {style}";
        /// `{style}`.
        cancel_style: template "fontDetails.cancelStyle" = "Cancel the download of {style}";
        /// `{styles}`: the count of styles, as `styles` says it; `{size}`.
        styles_and_size: template "fontDetails.stylesAndSize" = "{styles}, {size}";
        /// `{size}`.
        preview_note: template "fontDetails.previewNote" = "Preview downloads this font ({size}) for this session without installing it.";
        not_curated: "fontDetails.notCurated" = "Not curated";
        /// `{url}`.
        not_curated_note: template "fontDetails.notCuratedNote" = "This family comes from a source you added ({url}). Craft doesn't review its fonts or their licenses.";
        couldnt_install: "fontDetails.couldntInstall" = "Couldn't install";
        couldnt_remove: "fontDetails.couldntRemove" = "Couldn't remove";
        couldnt_download: "fontDetails.couldntDownload" = "Couldn't download";
        couldnt_update_system_fonts: "fontDetails.couldntUpdateSystemFonts" = "Couldn't update system fonts";
        retry: "fontDetails.retry" = "Retry";
        system_fonts_note: "fontDetails.systemFontsNote" = "System fonts are removed with your system's own font tools.";
        system_fonts_removal: "fontDetails.systemFontsRemoval" = "Remove it with your system's font tools";
        source: "fontDetails.source" = "Source";
        licence: "fontDetails.licence" = "License";
        files_fact: "fontDetails.filesFact" = "Files";
        scripts: "fontDetails.scripts" = "Scripts";
        /// `{n}` styles, all installed.
        styles_installed: count "fontDetails.stylesInstalled" = "{n} style installed" | "{n} styles installed";
        /// The empty list of styles.
        no_styles: "fontDetails.noStyles" = "No styles";
        /// `{n}` styles.
        styles: count "fontDetails.styles" = "{n} style" | "{n} styles";
        /// `{n}` languages.
        languages: template "fontDetails.languages" = "Languages · {n}";
        /// `{list}` of the first languages and `{n}` more.
        languages_more: template "fontDetails.languagesMore" = "{list} and {n} more";
        /// `{what}` the job, `{percent}` how far along.
        progress: template "fontDetails.progress" = "{what} {percent}";
        /// `{what}` the job.
        progress_unknown: template "fontDetails.progressUnknown" = "{what}…";
    }
}

fn weight_name(weight: u16) -> &'static str {
    match weight {
        0..=149 => "Thin",
        150..=249 => "ExtraLight",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "SemiBold",
        650..=749 => "Bold",
        750..=849 => "ExtraBold",
        _ => "Black",
    }
}

/// "Bold Italic", or "Variable 100–900" for a variable file. Style and weight names are the font's own English
/// names in every language.
fn file_label(file: &FontFile) -> String {
    let base = match file.axes.iter().find(|a| a.tag == "wght") {
        Some(a) => format!("Variable {}–{}", a.min.round() as u32, a.max.round() as u32),
        None => weight_name(file.weight).to_owned(),
    };
    match (file.is_italic(), file.weight) {
        (true, 350..=449) if file.axes.is_empty() => "Italic".to_owned(),
        (true, _) => format!("{base} Italic"),
        (false, _) => base,
    }
}

/// "Installed from" the source of a store family with `family`'s name, while `family` itself isn't installed, and the
/// note on it.
fn installed_from(panel: &FontsPanel, env: &Env, index: &Index, family: &Family, installed: &[FaceInfo]) -> Option<(String, String)> {
    let other = panel.installs.others(&family.source, &family.family).into_iter().next().filter(|_| installed.is_empty())?;
    let source = index.source(&other.source).map_or(other.source, |s| s.name.clone());
    let words = env.words::<FontsBrowseWords>();
    Some((words.installed_from.fill(&[("source", &source)]), words.installed_from_tip.fill(&[("source", &source)])))
}

fn licence_name(id: &str) -> &str {
    match id {
        "OFL" => "SIL Open Font License",
        "APACHE2" => "Apache License 2.0",
        "UFL" => "Ubuntu Font Licence",
        other => other,
    }
}

fn file_name(face: &FaceInfo) -> Option<String> {
    face.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())
}

/// The index file a face comes from: by PostScript name, else by weight and slant.
fn file_of<'a>(family: &'a Family, face: &FaceInfo) -> Option<&'a FontFile> {
    let by_name = file_name(face).and_then(|n| family.files.iter().find(|f| f.file_name() == n));
    let by_postscript = || face.postscript_name.as_ref().and_then(|ps| family.files.iter().find(|f| f.postscript.contains(ps)));
    by_name.or_else(by_postscript).or_else(|| family.files.iter().find(|f| f.has_weight(face.weight.round() as u16, face.italic)))
}

/// What the sheet asks of the panel once the pass has drawn it.
enum Do {
    Ask(Pending),
    Retry(Retry),
    Remove {
        faces: Vec<FaceInfo>,
        whole: bool,
    },
    AvailableToAll {
        key: StoreKey,
        files: Vec<PathBuf>,
        on: bool,
    },
    ReadLegal(LegalText),
    /// Report this installed face for the host to apply.
    Apply(Box<FaceInfo>),
    /// Cancel the displayed download by job ID.
    Cancel(u64),
}

/// A licence or NOTICE text as the sheet shows it.
enum LegalShown {
    /// Not read yet.
    Offer,
    Loading,
    Text(String),
    Failed(String),
}

/// The licence and NOTICE texts `family` has, as far as they are read.
fn legal_texts(panel: &FontsPanel, family: &Family) -> Vec<(LegalText, LegalShown)> {
    let files = [(LegalText::Notice, family.notice_file.is_some()), (LegalText::License, family.license_file_name().is_some())];
    files
        .into_iter()
        .filter(|(_, has)| *has)
        .filter_map(|(which, _)| {
            let shown = match panel.legal.get(&legal_key(family, which)) {
                None | Some(Legal::Refused) => LegalShown::Offer,
                Some(Legal::Loading { .. }) => LegalShown::Loading,
                Some(Legal::Ready(text)) => LegalShown::Text(text.clone()?),
                Some(Legal::Failed(error)) => LegalShown::Failed(error.clone()),
            };
            Some((which, shown))
        })
        .collect()
}

/// The job running for the whole family, as the header shows it.
struct Run {
    kind: Kind,
    fraction: Option<f32>,
    /// The job's ID if it can be canceled.
    cancel: Option<u64>,
}

impl Run {
    fn new(job: &Running, faces: &[FaceInfo]) -> Run {
        Run { kind: job.kind_for(faces), fraction: job.fraction(), cancel: job.can_cancel().then_some(job.id) }
    }
}

/// The sheet's Cancel controls, so that the focus has somewhere to go when the one that has it goes away.
struct CancelFocus {
    header_id: Id,
    /// The controls this pass showed, each with its job.
    shown: RefCell<Vec<(Id, u64)>>,
}

impl CancelFocus {
    fn new(header_id: Id) -> Self {
        Self { header_id, shown: RefCell::default() }
    }

    fn pressed(&self, button: &ButtonOutput, job: u64) -> bool {
        self.shown.borrow_mut().push((button.response.id, job));
        clicked(button)
    }
}

/// What the header's Remove all does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Removal {
    /// The family has nothing the store can remove.
    None,
    Allowed,
    /// The fonts belong to the system.
    System,
}

/// What a failed job left to show.
struct Failed {
    what: Kind,
    error: String,
    retry: Option<Retry>,
}

impl From<&Failure> for Failed {
    fn from(failure: &Failure) -> Self {
        Self { what: failure.kind, error: failure.error.clone(), retry: failure.retry.clone() }
    }
}

/// Whether the family's store fonts are in the OS user font folder for all apps, or why not.
struct SystemFonts {
    status: Option<(Label, Option<Tone>)>,
    key: StoreKey,
    /// The store files.
    files: Vec<PathBuf>,
    can_copy: bool,
    can_withdraw: bool,
}

impl SystemFonts {
    /// The line of the family named `family`; none when `faces` has no store font.
    fn read(panel: &mut FontsPanel, words: &DetailsWords, family: &str, faces: &[FaceInfo], busy: bool) -> Option<SystemFonts> {
        let files: Vec<PathBuf> = faces.iter().filter(|f| f.source == Source::Store).filter_map(|f| f.path.clone()).collect();
        if files.is_empty() {
            return None;
        }
        let owner = panel.installs.owner_of_files(&files);
        let key = owner.map_or_else(|| StoreKey { source: String::new(), family: family.to_owned() }, StoreKey::from);
        let family_key = family_key(&key.source, &key.family);
        let issue = panel.system_font_issues.get(&family_key);
        let not_here = panel.installer.available_to_all_unsupported();
        let shared = not_here.is_none() && panel.installer.is_available_to_all(&key.family, &files);
        let pending = shared
            && match &panel.pending_copies {
                Some((cached_key, cached_files, pending)) if cached_key == &key && cached_files == &files => *pending,
                _ => {
                    let pending = !panel.installer.not_yet_available(&key.family, &files).is_empty();
                    panel.pending_copies = Some((key.clone(), files.clone(), pending));
                    pending
                }
            };
        let available = shared && !pending;
        let status = if issue.is_some() || panel.left_in_place.contains_key(&family_key) {
            None
        } else if let Some(reason) = not_here {
            Some((Label::from(words.only_craft_apps.fill(&[("reason", &reason)])), None))
        } else if available {
            Some((words.available_to_all.clone(), None))
        } else if pending {
            Some((words.styles_not_copied.clone(), Some(Tone::Warn)))
        } else {
            Some((words.kept_in_craft_apps.clone(), None))
        };
        let busy = busy || faces.iter().any(|face| panel.jobs.removing(face));
        let can_change = panel.installer.available_to_all_supported() && !busy;
        let can_copy = can_change
            && (!available || matches!(issue, Some(SystemFontIssue::Refused(_) | SystemFontIssue::CopyFailed(_) | SystemFontIssue::ChoiceFailed(_))));
        let can_withdraw = can_change && (shared || issue.is_some());
        Some(SystemFonts { status, key, files, can_copy, can_withdraw })
    }

    fn show(&self, ui: &mut Ui, words: &DetailsWords, todo: &mut Vec<Do>) {
        Row::new().wrap(true).show(ui, |ui, _| {
            if let Some((label, tone)) = &self.status {
                let text = Text::new(label.clone());
                match tone {
                    Some(tone) => text.tone(*tone),
                    None => text.shade(Shade::Muted),
                }
                .show(ui);
            }
            if self.can_copy && clicked(&Link::new(words.make_available.clone()).show(ui)) {
                todo.push(Do::AvailableToAll { key: self.key.clone(), files: self.files.clone(), on: true });
            }
            if self.can_withdraw && clicked(&Link::new(words.keep_in_craft_apps.clone()).show(ui)) {
                todo.push(Do::AvailableToAll { key: self.key.clone(), files: self.files.clone(), on: false });
            }
        });
    }
}

/// What the panel says about a problem changing a family's system font copies.
pub(crate) fn system_font_issue_text(words: &DetailsWords, issue: &SystemFontIssue) -> String {
    let conflict = match issue {
        SystemFontIssue::CopyFailed(error) => return words.copy_failed.fill(&[("error", error)]),
        SystemFontIssue::WithdrawalFailed(error) => return words.withdrawal_failed.fill(&[("error", error)]),
        SystemFontIssue::ChoiceFailed(error) => return words.choice_failed.fill(&[("error", error)]),
        SystemFontIssue::Refused(conflicts) => conflicts.first(),
    };
    let file = conflict.map(|c| c.path.display().to_string()).unwrap_or_default();
    match conflict.and_then(|c| c.postscript.as_deref()) {
        Some(name) => words.copy_name_taken.fill(&[("file", &file), ("name", name)]),
        None => words.copy_in_the_way.fill(&[("file", &file)]),
    }
}

pub(crate) fn copies_left_in_place_text(words: &DetailsWords, files: &[PathBuf]) -> String {
    let files = files.iter().map(|file| file.display().to_string()).collect::<Vec<_>>().join(", ");
    words.copies_left_in_place.fill(&[("files", &files)])
}

/// A variable file drawn by the preview service, and its axes.
struct FileAxes {
    sha256: String,
    label: String,
    axes: Vec<FontAxis>,
}

/// Everything the sheet shows, read from the panel before the pass draws it.
struct Sheet {
    title: String,
    byline: Option<String>,
    hero: Option<HeldFace>,
    /// Install All is the main action of the view.
    leads: bool,
    /// The question about downloads waits for its answer beside the pane, which can't install until then.
    held: bool,
    run: Option<Run>,
    badge: Option<Label>,
    /// "Installed from" another source with the family's name, and the note on it.
    installed_from: Option<(String, String)>,
    /// The family's position in the index when it can be installed whole.
    install_all: Option<usize>,
    /// Whether Install all's menu offers installing for all apps or for Craft apps only.
    destinations: bool,
    removal: Removal,
    store: Vec<FaceInfo>,
    preview: Option<Pending>,
    /// How many styles there are, and the size of their download.
    summary: String,
    system_fonts: Option<SystemFonts>,
    preview_note: Option<String>,
    uncurated: Option<String>,
    failure: Option<Failed>,
    lines: Vec<StyleLine>,
    /// The family's files, by position, whose styles the preview service draws.
    subset_files: Vec<usize>,
    /// The variable files among them, with the sliders of their axes.
    axes: Vec<FileAxes>,
    facts: Vec<(Label, String)>,
    languages: Vec<String>,
    /// The web page of the family's own project.
    upstream: Option<String>,
    legal: Vec<(LegalText, LegalShown)>,
    /// The family's position in the index; none for an installed family, whose styles cannot be installed.
    index: Option<usize>,
    sample: String,
    selected: Option<String>,
}

/// What the details sheet reports.
#[derive(Debug)]
#[non_exhaustive]
pub(crate) struct DetailsOutput {
    /// The dialog's response.
    pub response: Response,
    /// The sheet closed in this pass: Escape, its close action, a press outside it or a family that is gone.
    pub closed: bool,
}

impl Outcome for DetailsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The sheet of the family `panel.detail` names: a dialog on the modal preset, closed by Escape, its close action or a
/// press outside it, which reaches nothing below.
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub(crate) struct DetailsSheet<'a> {
    panel: &'a mut FontsPanel,
}

impl<'a> DetailsSheet<'a> {
    /// The sheet of `panel`'s open detail.
    pub(crate) fn new(panel: &'a mut FontsPanel) -> Self {
        DetailsSheet { panel }
    }

    /// Shows the sheet; the panel's detail is cleared when it closes.
    pub(crate) fn show(self, ui: &mut Ui) -> DetailsOutput {
        let DetailsSheet { panel } = self;
        let env = Env::of(ui);
        let Some(mut details) = Details::read(panel, ui, &env, Place::Dialog) else {
            return DetailsOutput { response: ui.response(), closed: true };
        };
        let mut open = true;
        // The sheet is for reading: no field of it takes the keyboard when it opens.
        let dialog = Dialog::prompt(details.words.title.clone())
            .initial_focus(Initial::Keep)
            // With the most width below, one width for every family.
            .message_line()
            .overlay(|overlay| {
                let dismiss = overlay.dismiss.outside(Outside::Absorb);
                overlay.dismiss(dismiss).most_width(LeastWidth::Line)
            })
            .opened(Bind::bound(&mut open));
        let ctx = ui.ctx().clone();
        let axes = &mut panel.detail_axes;
        let contents = &mut details;
        let (mut shown, stops) = focus::stops_in(&ctx, || dialog.show(ui, |ui, _| contents.show(ui, &env, axes)));
        details.keep_focus(panel, &ctx, &env, stops.first);
        if !craft_ui::runtime::frame::will_rerun(&ctx) {
            shown.settle(|_, ()| details.request(panel));
        }
        let closed = shown.output.closed.is_some();
        if closed {
            panel.detail = None;
        }
        let host = env.view().host().cloned();
        details.act(panel, host.as_ref());
        DetailsOutput { response: shown.output.response, closed }
    }
}

/// Where the details of a family show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// In a dialog over the panel.
    Dialog,
    /// In the pane beside the list.
    Pane,
}

/// The details of the family `panel.detail` names, for one pass: what they show, and what was pressed in them.
pub(crate) struct Details {
    sheet: Sheet,
    place: Place,
    words: Arc<DetailsWords>,
    /// The family's key.
    key: Option<String>,
    problems: [Option<(&'static str, Label)>; 3],
    failure: Option<String>,
    leftovers: Option<String>,
    cancel_focus: CancelFocus,
    /// The Cancel that held the focus before this pass, and its job.
    held: Option<(Id, u64)>,
    /// A press in this pass gives the focus to what it hits.
    pressed: bool,
    todo: Vec<Do>,
}

impl Details {
    /// The details of the panel's open family; without one, or when it is gone, the panel's detail is cleared.
    pub(crate) fn read(panel: &mut FontsPanel, ui: &Ui, env: &Env, place: Place) -> Option<Details> {
        let words = env.words::<DetailsWords>();
        if place == Place::Dialog {
            panel.read_notice(env.view().host());
        }
        let Some(sheet) = Sheet::read(panel, env, &words) else {
            panel.detail = None;
            return None;
        };
        let index = panel.index();
        let detail_key = sheet.system_fonts.as_ref().map(|fonts| family_key(&fonts.key.source, &fonts.key.family)).or_else(|| {
            let family = index.as_ref()?.families().get(sheet.index?)?;
            Some(family_key(&family.source, &family.family))
        });
        // Beside the list, the list shows the panel's own problems.
        let problems = match place {
            Place::Dialog => panel.notice_labels(ui, &env.words::<FontsPanelWords>(), detail_key.as_deref()),
            Place::Pane => Default::default(),
        };
        let [failure, leftovers] = detail_key.as_deref().map_or([None, None], |key| panel.system_font_messages(&words, key));
        let cancel_focus = CancelFocus::new(ui.scope_id().with("font-details-cancel"));
        let held = panel.detail_cancels.iter().copied().find(|(id, _)| focus::has(ui.ctx(), *id));
        let pressed = ui.input(|input| input.pointer.any_pressed());
        Some(Details { sheet, place, words, key: detail_key, problems, failure, leftovers, cancel_focus, held, pressed, todo: Vec::new() })
    }

    /// Shows the details in `ui`; `axes` are the values of the axis sliders by file.
    pub(crate) fn show(&mut self, ui: &mut Ui, env: &Env, axes: &mut HashMap<String, AxisValues>) {
        let Details { sheet, place, words, key, problems, failure, leftovers, cancel_focus, todo, .. } = self;
        Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
            Stack::new().fill_width().gap(Gap::Section).id_salt("head").show(ui, |ui, _| {
                for (salt, problem) in problems.iter().flatten() {
                    Notice::new(Tone::Bad, problem.clone()).id_salt(*salt).announce(Politeness::Assertive).show(ui);
                }
                if let Some(failure) = failure {
                    Notice::new(Tone::Bad, failure.clone()).id_salt(("system-font-failure", &*key)).announce(Politeness::Assertive).show(ui);
                }
                if let Some(leftovers) = leftovers {
                    Notice::new(Tone::Warn, leftovers.clone()).id_salt(("system-font-leftovers", &*key)).announce(Politeness::Assertive).show(ui);
                }
                sheet.header(ui, env, words, *place, cancel_focus, todo);
            });
            sheet.styles(ui, words, *place, cancel_focus, todo);
            Stack::new().fill_width().id_salt("body").show(ui, |ui, _| sheet.body(ui, env, words, axes, todo));
        });
    }

    /// Moves the focus of a Cancel that went away with its job to `first`, the first control of the details, and keeps
    /// the shown ones for the next pass.
    pub(crate) fn keep_focus(&mut self, panel: &mut FontsPanel, ctx: &egui::Context, env: &Env, first: Option<FocusTarget>) {
        let cancels = || {
            self.sheet.run.iter().filter_map(|run| run.cancel).chain(self.sheet.lines.iter().filter_map(|line| match line.action {
                Action::Downloading(job, _) => Some(job),
                _ => None,
            }))
        };
        let gone = self.held.filter(|(_, job)| !cancels().any(|current| current == *job));
        if let Some((_, job)) = gone {
            if let Some(target) = first.filter(|_| !self.pressed) {
                focus::request(ctx, target);
            }
            // The end of a job, canceled or not, is announced when it comes.
            if let Some(run) = panel.jobs.get(job).filter(|run| run.kind == Kind::Install && !run.canceled()) {
                announce(ctx, progress_text(env, &self.words, &self.words.installing, run.fraction()), Politeness::Polite);
            }
        }
        panel.detail_cancels = self.cancel_focus.shown.take();
        if let Some(cancel) = self.held.filter(|(_, job)| gone.is_none() && !panel.detail_cancels.iter().any(|(_, shown)| shown == job)) {
            // A row scrolled out of view is not shown and can keep the focus.
            panel.detail_cancels.push(cancel);
        }
    }

    /// Asks the preview service for what the details draw. Called once in a pass, after the list's own request.
    pub(crate) fn request(&self, panel: &mut FontsPanel) {
        let index = panel.index();
        let text = self.sheet.preview_text();
        let family = self.sheet.index.zip(index.as_deref()).and_then(|(i, index)| Some((index, index.families().get(i)?, text)));
        panel.subsets.request_detail(family, &self.sheet.subset_files);
    }

    /// Does what was pressed in the pass.
    pub(crate) fn act(self, panel: &mut FontsPanel, host: Option<&Arc<Host>>) {
        let sheet = &self.sheet;
        for action in self.todo {
            match action {
                Do::Ask(pending) => panel.ask(host, pending),
                Do::Retry(retry) => panel.retry(host, retry),
                Do::Remove { faces, whole } => panel.remove(host, &sheet.title, &faces, whole, panel.injected),
                Do::ReadLegal(which) => {
                    if let Some(i) = sheet.index {
                        panel.load_legal(host, i, which);
                    }
                }
                Do::AvailableToAll { key, files, on } => panel.set_available_to_all(host, key, files, on),
                Do::Apply(face) => panel.applied = Some(*face),
                Do::Cancel(id) => panel.jobs.cancel(id),
            }
        }
    }
}

impl Sheet {
    fn preview_text(&self) -> PreviewText<'_> {
        PreviewText { ordinary: &self.sample, selected: self.selected.as_deref() }
    }

    /// The sheet of the panel's open detail; `None` when there is none or its family is gone.
    fn read(panel: &mut FontsPanel, env: &Env, words: &DetailsWords) -> Option<Sheet> {
        let mut sheet = match panel.detail.clone()? {
            Detail::Family(i) => Sheet::family(panel, env, words, i),
            Detail::Installed(name, source) => Sheet::installed(panel, env, words, &name, source),
        }?;
        Lines::number_repeats(&mut sheet.lines);
        Some(sheet)
    }

    fn family(panel: &mut FontsPanel, env: &Env, words: &DetailsWords, i: usize) -> Option<Sheet> {
        let index = panel.index()?;
        let family = index.families().get(i).cloned()?;
        let key = family_key(&family.source, &family.family);
        let installed = panel.installs.faces(&family.source, &family.family);
        let store: Vec<FaceInfo> = installed.iter().filter(|f| f.source == Source::Store).cloned().collect();
        let on_system = !installed.is_empty() && store.is_empty();
        let previewed = panel.previewed.get(&key).cloned();
        let jobs: Vec<&Running> = panel.jobs.related(&store, |job| job.matches(&family.source, &family.family)).collect();
        let (source, curated) = source_label(&index, &family);
        let names = env.words::<FontsPanelWords>();
        let byline = (!family.designer.is_empty()).then(|| words.designed_by.fill(&[("designer", &family.designer)]));
        let hero = regular(&installed).cloned().map(|f| HeldFace::local(Owner::Installed, f, &panel.catalog));
        let hero = hero.or_else(|| previewed.as_deref().and_then(regular).cloned().map(|f| HeldFace::local(Owner::Preview, f, &panel.previews)));
        let size = env.units().file_size(family.size());
        let all_installed =
            !installed.is_empty() && (on_system || family.files.iter().all(|f| store.iter().any(|x| file_name(x).as_deref() == Some(f.file_name()))));
        let run = jobs.iter().find(|job| job.file.is_none() || job.removes_any(&store)).map(|job| Run::new(job, &store));
        let installed_word = if on_system { &words.installed_on_system } else { &words.installed };
        let sample = panel.family_sample(&index, &family);
        let text = PreviewText { ordinary: &sample, selected: panel.selected_text.as_deref() };
        let unseen = installed.is_empty() && previewed.is_none() && !panel.subsets.draws_detail(&index, &family, text);
        let uncurated = (!curated).then(|| index.source_of(&family).and_then(|f| f.user_url.clone()).unwrap_or_default());
        let failure = panel.removal_failure(&store).or_else(|| panel.failed.get(&key)).map(Failed::from);
        let styles = FamilyStyles {
            panel,
            names: &names,
            words,
            index: &index,
            family: &family,
            text,
            installed: &installed,
            store: &store,
            on_system,
            previewed: previewed.as_deref(),
            jobs: &jobs,
        };
        let (lines, subset_files) = styles.lines();
        let axes = styles.axes(&subset_files);
        let busy = !jobs.is_empty();
        let system_fonts = SystemFonts::read(panel, words, &family.family, &store, busy);
        let hero = hero.or_else(|| lines.iter().find_map(|line| line.face.clone()));
        let not_curated = env.view().resolve(&words.not_curated);
        let source_fact = if curated { source.to_owned() } else { format!("{source} · {}", not_curated.as_str()) };
        let facts = family_facts(words, &index, &family, source_fact);
        let summary = words.styles_and_size.fill(&[("styles", &counted(env, words, &lines)), ("size", &size)]);
        // Most speakers first: the list is cut short.
        let mut languages: Vec<_> = family.languages(&index).filter(|l| !l.historical).collect();
        languages.sort_by(|a, b| b.population.cmp(&a.population).then_with(|| a.name.cmp(&b.name)));
        Some(Sheet {
            title: family.family.clone(),
            byline,
            hero,
            // Beside the list, the family the question is about keeps its main button, faded, while the question waits.
            leads: panel.asking.as_ref().is_none_or(|(pending, _)| panel.pane && pending.family() == i),
            held: panel.pane && panel.asking.is_some(),
            run,
            badge: all_installed.then(|| installed_word.clone()),
            installed_from: installed_from(panel, env, &index, &family, &installed),
            install_all: (!all_installed).then_some(i),
            destinations: panel.installer.available_to_all_supported(),
            removal: if store.is_empty() || store.iter().any(|face| panel.jobs.removing(face)) { Removal::None } else { Removal::Allowed },
            store,
            preview: unseen.then_some(Pending::Preview(i)),
            summary,
            system_fonts,
            preview_note: unseen.then(|| words.preview_note.fill(&[("size", &size)])),
            uncurated,
            failure,
            lines,
            subset_files,
            axes,
            facts,
            languages: languages.into_iter().map(|l| l.name.clone()).collect(),
            upstream: family.upstream.clone().filter(|url| url.starts_with("https://") || url.starts_with("http://")),
            legal: legal_texts(panel, &family),
            index: Some(i),
            sample,
            selected: panel.selected_text.clone(),
        })
    }

    fn installed(panel: &mut FontsPanel, env: &Env, words: &DetailsWords, name: &str, source: Source) -> Option<Sheet> {
        let family = panel.installed.iter().find(|f| f.source == source && same_family_name(&f.name, name)).cloned()?;
        let names = env.words::<FontsPanelWords>();
        let hero = regular(&family.faces).cloned().map(|f| HeldFace::local(Owner::Installed, f, &panel.catalog));
        let mut jobs = panel.jobs.related(&family.faces, |job| panel.installs.installed_job(&family, job));
        let first = jobs.next();
        let run = first.into_iter().chain(jobs).find(|job| job.file.is_none() || job.kind == Kind::Install).map(|job| Run::new(job, &family.faces));
        let busy = first.is_some();
        let lines: Vec<StyleLine> = family
            .faces
            .iter()
            .map(|face| {
                let action = if panel.jobs.removing(face) {
                    Action::Running(Kind::Remove, None)
                } else if face.source == Source::Store {
                    Action::Remove(Box::new(face.clone()))
                } else {
                    Action::None
                };
                StyleLine::new(
                    StyleKey::installed(face),
                    style_name(&names, face),
                    Some(HeldFace::local(Owner::Installed, face.clone(), &panel.catalog)),
                    action,
                )
                .applying(panel.applies(face).then(|| face.clone()))
            })
            .collect();
        let mut files: Vec<_> = family.faces.iter().filter_map(|f| f.path.clone()).collect();
        files.sort();
        files.dedup();
        let facts = vec![
            (words.source.clone(), source_name(&names, source).as_str().to_owned()),
            (words.files_fact.clone(), env.format().integer(files.len() as u64)),
        ];
        Some(Sheet {
            title: family.name.clone(),
            byline: None,
            hero,
            leads: panel.asking.is_none(),
            held: panel.pane && panel.asking.is_some(),
            run,
            badge: None,
            installed_from: None,
            install_all: None,
            destinations: false,
            removal: if family.faces.iter().any(|face| panel.jobs.removing(face)) {
                Removal::None
            } else if family.removable() {
                Removal::Allowed
            } else {
                Removal::System
            },
            store: family.faces.clone(),
            preview: None,
            summary: counted(env, words, &lines),
            system_fonts: SystemFonts::read(panel, words, &family.name, &family.faces, busy),
            preview_note: None,
            uncurated: None,
            failure: panel.installed_failure(&family).map(Failed::from),
            lines,
            subset_files: Vec::new(),
            axes: Vec::new(),
            facts,
            languages: Vec::new(),
            upstream: None,
            legal: Vec::new(),
            index: None,
            sample: panel.installed_sample(&family.name),
            selected: None,
        })
    }

    /// The letters in the family's face, its name and designer, and the family's install and remove controls. The pane
    /// stacks them; the dialog has the letters in a well, and the install control at the end of the name.
    fn header(&self, ui: &mut Ui, env: &Env, words: &DetailsWords, place: Place, cancel_focus: &CancelFocus, todo: &mut Vec<Do>) {
        if let Some(face) = &self.hero {
            let wanted = if place == Place::Pane { HERO_PANE } else { HERO_DIALOG };
            let letters = if draws(face, wanted) { wanted.to_owned() } else { self.sample.chars().take(HERO_CHARS).collect() };
            match place {
                Place::Pane => {
                    FontSample::new(format!("{}: {letters}", self.title), letters, HeldFace::sample(Some(face)), HERO_POINTS).show(ui);
                }
                Place::Dialog => {
                    SampleWell::new(&self.title, letters, face, HERO_POINTS).show(ui);
                }
            }
        }
        let name = |ui: &mut Ui| {
            Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                Text::new(self.title.clone()).role(TypeRole::Heading).show(ui);
                if let Some(byline) = &self.byline {
                    Text::new(byline.clone()).shade(Shade::Muted).show(ui);
                }
            });
        };
        let summary = |ui: &mut Ui| {
            Text::new(self.summary.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        };
        match place {
            Place::Pane => {
                name(ui);
                Stack::new().fill_width().id_salt("controls").show(ui, |ui, _| {
                    Row::new().wrap(true).show(ui, |ui, _| {
                        self.lead(ui, env, words, place, cancel_focus, todo);
                        summary(ui);
                    });
                    self.more(ui, words, todo);
                });
            }
            Place::Dialog => {
                Stack::new().fill_width().id_salt("controls").show(ui, |ui, _| {
                    Grid::new(&HEAD_COLUMNS).fill_width().show(ui, |ui, _| {
                        name(ui);
                        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
                            self.lead(ui, env, words, place, cancel_focus, todo);
                            Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| summary(ui));
                        });
                    });
                    self.more(ui, words, todo);
                });
            }
        }
    }

    /// The family's main control: Install All, the running job with its Cancel, or that every style is installed. In the
    /// dialog Install All ends at the column's edge, as the summary under it does, which can be wider than the button.
    fn lead(&self, ui: &mut Ui, env: &Env, words: &DetailsWords, place: Place, cancel_focus: &CancelFocus, todo: &mut Vec<Do>) {
        if let Some(run) = &self.run {
            let what = match run.kind {
                Kind::Install => &words.installing,
                Kind::Remove => &words.removing,
                Kind::Preview => &words.downloading,
                Kind::SystemFonts => &words.updating_system_fonts,
            };
            progress(ui, env, words, what, run.fraction);
            if let Some(id) = run.cancel {
                let cancel = Button::new(words.cancel.clone())
                    .id(cancel_focus.header_id)
                    .description(words.cancel_download.as_str())
                    .variant(Variant::SECONDARY)
                    .show(ui);
                if cancel_focus.pressed(&cancel, id) {
                    todo.push(Do::Cancel(id));
                }
            }
            return;
        }
        if let Some(badge) = &self.badge {
            Badge::new(badge.clone()).variant(Variant::look(Emphasis::Soft, Tone::Good)).show(ui);
        }
        if let Some(i) = self.install_all {
            let share = match place {
                Place::Pane => self.install_button(ui, words),
                Place::Dialog => {
                    let mut share = None;
                    Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| share = self.install_button(ui, words));
                    share
                }
            };
            if let Some(share) = share {
                todo.push(Do::Ask(Pending::Install(i, share)));
            }
        }
    }

    /// The family's other controls and the notes on it, each only where it applies.
    fn more(&self, ui: &mut Ui, words: &DetailsWords, todo: &mut Vec<Do>) {
        Row::new().wrap(true).show(ui, |ui, _| {
            if let Some((badge, tip)) = &self.installed_from {
                Badge::new(Label::from(badge.clone())).variant(Variant::look(Emphasis::Soft, Tone::Neutral)).tooltip(tip.clone()).show(ui);
            }
            if self.run.is_some() {
                return;
            }
            match self.removal {
                Removal::Allowed => {
                    if clicked(&Button::new(words.remove_all.clone()).variant(Variant::SECONDARY).show(ui)) {
                        todo.push(Do::Remove { faces: self.store.clone(), whole: true });
                    }
                }
                Removal::System => {
                    Button::new(words.remove_all.clone()).enabled(false).tooltip(words.system_fonts_note.clone()).show(ui);
                    Text::new(words.system_fonts_removal.clone()).shade(Shade::Faint).show(ui);
                }
                Removal::None => {}
            }
            if let Some(pending) = &self.preview
                && clicked(&Button::new(words.preview.clone()).variant(Variant::SECONDARY).enabled(!self.held).show(ui))
            {
                todo.push(Do::Ask(pending.clone()));
            }
        });
        if let Some(system_fonts) = &self.system_fonts {
            system_fonts.show(ui, words, todo);
        }
        if let Some(note) = &self.preview_note {
            Text::new(note.clone()).shade(Shade::Muted).show(ui);
        }
        if let Some(url) = &self.uncurated {
            Notice::new(Tone::Warn, words.not_curated_note.fill(&[("url", url)])).title(words.not_curated.clone()).show(ui);
        }
        if let Some(failure) = &self.failure {
            let what = match failure.what {
                Kind::Install => &words.couldnt_install,
                Kind::Remove => &words.couldnt_remove,
                Kind::Preview => &words.couldnt_download,
                Kind::SystemFonts => &words.couldnt_update_system_fonts,
            };
            let mut notice = Notice::new(Tone::Bad, failure.error.clone()).title(what.clone());
            if failure.retry.is_some() {
                notice = notice.action(NoticeAction::new(words.retry.clone()).enabled(!self.held));
            }
            let out = notice.show(ui);
            if out.action.is_some()
                && let Some(retry) = &failure.retry
            {
                todo.push(Do::Retry(retry.clone()));
            }
        }
    }

    /// Install All, with a menu that chooses where the fonts go when they can be copied into the OS user font folder.
    /// `None` when not pressed; `Some(None)` for the button itself (the family's choice, else the setting), else the
    /// choice.
    fn install_button(&self, ui: &mut Ui, words: &DetailsWords) -> Option<Option<bool>> {
        let look = if self.leads { Variant::PRIMARY } else { Variant::SECONDARY };
        if !self.destinations {
            return clicked(&Button::new(words.install_all.clone()).variant(look).enabled(!self.held).show(ui)).then_some(None);
        }
        let entries = [Entry::new(true, words.install_all_apps.clone()), Entry::new(false, words.install_craft_apps.clone())];
        let button = SplitButton::new(words.install_all.clone(), &entries).arrow_label(words.install_all_options.clone());
        let out = button.variant(look).enabled(!self.held).show(ui);
        out.chosen.map(Some).or_else(|| out.activated.then_some(None))
    }

    /// The facts, the axis sliders of each variable file under its name, the languages, and the project's page with the
    /// license and NOTICE texts.
    fn body(&self, ui: &mut Ui, env: &Env, words: &DetailsWords, axes: &mut HashMap<String, AxisValues>, todo: &mut Vec<Do>) {
        FieldGroup::new(self.title.clone()).show(ui, |ui, _| {
            for (label, value) in &self.facts {
                Field::new(label.clone()).value(value.clone()).show(ui, |ui, _| {
                    Text::new(value.clone()).show(ui);
                });
            }
        });
        for file in &self.axes {
            let values = axes.entry(file.sha256.clone()).or_default();
            Section::new(file.label.clone()).initially_open(false).id_salt(("axes", &file.sha256)).show(ui, |ui, _| {
                AxisSliders::new(file.label.clone(), &file.axes, Bind::bound(values)).optical_size(OPTICAL_SIZE).show(ui);
            });
        }
        self.spoken(ui, env, words);
        self.licence(ui, words, todo);
    }

    /// The styles, each over a rule; in the dialog, whose list has no pane's edge near it, under one too.
    fn styles(&self, ui: &mut Ui, words: &DetailsWords, place: Place, cancel_focus: &CancelFocus, todo: &mut Vec<Do>) {
        let source = Lines::new(&self.lines);
        let text = self.preview_text();
        let shown = Stack::new().fill_width().gap(Gap::None).id_salt("styles").show(ui, |ui, _| {
            if place == Place::Dialog {
                Divider::horizontal().show(ui);
            }
            StyleList::new(self.title.clone(), words.no_styles.clone()).show_items(ui, &source, &mut |key, _| {
                let line = source.row(key);
                let selected = line.stock_selection || matches!(&line.face, Some(HeldFace::Local { .. }));
                let sample = text.selected.filter(|_| selected).unwrap_or(text.ordinary);
                StyleRow::new(line, &self.title, sample, words, cancel_focus).held(self.held).apply_in_use(place == Place::Pane)
            })
        });
        let Some(out) = shown.inner else { return };
        for event in out.events {
            let CollectionEvent::Item(key, pressed) = event else { continue };
            let Some(line) = source.get(&key) else { continue };
            if pressed == Pressed::Apply {
                todo.extend(line.apply.clone().map(Do::Apply));
                continue;
            }
            match &line.action {
                Action::Downloading(id, _) => todo.push(Do::Cancel(*id)),
                Action::Install(path) => {
                    if let Some(i) = self.index {
                        todo.push(Do::Ask(Pending::InstallFile(i, path.clone())));
                    }
                }
                Action::Remove(face) => todo.push(Do::Remove { faces: vec![(**face).clone()], whole: false }),
                _ => {}
            }
        }
    }

    /// The languages, in a section that starts closed.
    fn spoken(&self, ui: &mut Ui, env: &Env, words: &DetailsWords) {
        if self.languages.is_empty() {
            return;
        }
        let count = env.format().integer(self.languages.len() as u64);
        let mut text = self.languages.iter().take(LANGUAGES_SHOWN).cloned().collect::<Vec<_>>().join(", ");
        if self.languages.len() > LANGUAGES_SHOWN {
            let more = env.format().integer((self.languages.len() - LANGUAGES_SHOWN) as u64);
            text = words.languages_more.fill(&[("list", &text), ("n", &more)]);
        }
        Section::new(Label::from(words.languages.fill(&[("n", &count)]))).initially_open(false).id_salt("languages").show(ui, |ui, _| {
            Text::new(text.clone()).shade(Shade::Muted).show(ui);
        });
    }
}

/// Whether `face` has a glyph for each letter of `text`. A whole face is taken to have the Latin letters it is asked for.
fn draws(face: &HeldFace, text: &str) -> bool {
    match face {
        HeldFace::Local { .. } => true,
        HeldFace::Subset(font) => skrifa::FontRef::from_index(&font.bytes, 0).is_ok_and(|font| {
            let map = skrifa::MetadataProvider::charmap(&font);
            text.chars().filter(|c| !c.is_whitespace()).all(|c| map.map(c).is_some())
        }),
    }
}

/// How many styles `lines` hold, and that they are installed when all of them are.
fn counted(env: &Env, words: &DetailsWords, lines: &[StyleLine]) -> String {
    let total = lines.iter().filter(|line| !line.sliders).count();
    let installed = lines.iter().filter(|line| line.face.as_ref().is_some_and(HeldFace::installed)).count();
    let words = if installed == total { &words.styles_installed } else { &words.styles };
    words.text(total as u64, &env.format().integer(total as u64))
}

impl Sheet {
    /// The project's page, and the licence and NOTICE texts: each a button that reads it, then the text, or why it
    /// couldn't be read.
    fn licence(&self, ui: &mut Ui, words: &DetailsWords, todo: &mut Vec<Do>) {
        if let Some(url) = &self.upstream {
            let shown = url.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
            Link::new(shown.to_owned()).url(url.clone()).wrap(Wrap::Elide).description(words.upstream.fill(&[("url", url)])).show(ui);
        }
        for (at, (which, shown)) in self.legal.iter().enumerate() {
            let (show, title) = match which {
                LegalText::License => (&words.show_licence, &words.licence_text),
                LegalText::Notice => (&words.show_notice, &words.notice_text),
            };
            let read = match shown {
                LegalShown::Offer => clicked(&Button::new(show.clone()).variant(Variant::SECONDARY).show(ui)),
                LegalShown::Loading => {
                    Text::new(words.loading_text.clone()).shade(Shade::Muted).show(ui);
                    false
                }
                LegalShown::Text(text) => {
                    Text::new(title.clone()).shade(Shade::Faint).show(ui);
                    TextField::new(title.clone(), Bind::given(text.clone()))
                        .lines(LEGAL_LEAST_LINES)
                        .max_lines(LEGAL_LINES)
                        .sizing(Sizing::FillWidth)
                        .mono()
                        .read_only(true)
                        .show(ui);
                    false
                }
                LegalShown::Failed(error) => {
                    let retry = NoticeAction::new(words.retry.clone());
                    Notice::new(Tone::Bad, error.clone()).id_salt(("legal", at)).title(title.clone()).action(retry).show(ui).action.is_some()
                }
            };
            if read {
                todo.push(Do::ReadLegal(*which));
            }
        }
    }
}

/// A job's progress: the job and the percent done when known, with a bar.
fn progress(ui: &mut Ui, env: &Env, words: &DetailsWords, what: &Label, fraction: Option<f32>) {
    let text = progress_text(env, words, what, fraction);
    Text::new(text.clone()).shade(Shade::Muted).show(ui);
    match fraction {
        Some(f) => Progress::new(f).label(text).show(ui),
        None => Progress::indeterminate().label(text).show(ui),
    };
}

fn progress_text(env: &Env, words: &DetailsWords, what: &Label, fraction: Option<f32>) -> String {
    let what = env.view().resolve(what);
    match fraction {
        Some(f) => words.progress.fill(&[("what", what.as_str()), ("percent", &env.format().percent(f64::from(f), 0))]),
        None => words.progress_unknown.fill(&[("what", what.as_str())]),
    }
}

/// The styles of a family of the index, as its sheet lists them.
struct FamilyStyles<'a> {
    panel: &'a FontsPanel,
    names: &'a FontsPanelWords,
    words: &'a DetailsWords,
    index: &'a Index,
    family: &'a Family,
    text: PreviewText<'a>,
    installed: &'a [FaceInfo],
    store: &'a [FaceInfo],
    on_system: bool,
    previewed: Option<&'a [FaceInfo]>,
    /// The family's jobs, queued or running.
    jobs: &'a [&'a Running],
}

impl FamilyStyles<'_> {
    /// The family's job of `kind` for the one file at `path`; none without a path.
    fn job(&self, kind: Kind, path: Option<&str>) -> Option<&Running> {
        let path = path?;
        self.jobs
            .iter()
            .copied()
            .find(|job| job.kind == kind && job.file.as_deref() == Some(path) && job.matches(&self.family.source, &self.family.family))
    }

    /// The rows: the installed faces, then the index files not installed, as the previewed faces when the preview has
    /// them, else as the preview service draws them; and the files, by position, of the last kind.
    fn lines(&self) -> (Vec<StyleLine>, Vec<usize>) {
        let mut lines = Vec::new();
        let mut subset_files = Vec::new();
        for face in self.installed {
            let action = if self.panel.jobs.removing(face) {
                Action::Running(Kind::Remove, None)
            } else if face.source == Source::Store {
                Action::Remove(Box::new(face.clone()))
            } else {
                Action::None
            };
            lines.push(self.line(StyleKey::installed(face), Owner::Installed, face, action).applying(self.panel.applies(face).then(|| face.clone())));
        }
        if self.on_system {
            return (lines, subset_files);
        }
        for (n, file) in self.family.files.iter().enumerate() {
            if self.store.iter().any(|x| file_name(x).as_deref() == Some(file.file_name())) {
                continue;
            }
            let preview_faces: Vec<&FaceInfo> =
                self.previewed.unwrap_or_default().iter().filter(|f| file_of(self.family, f).is_some_and(|x| x.path == file.path)).collect();
            let action = match self.job(Kind::Install, Some(&file.path)) {
                Some(job) if job.can_cancel() => Action::Downloading(job.id, job.fraction()),
                Some(job) => Action::Running(Kind::Install, job.fraction()),
                None => Action::Install(file.path.clone()),
            };
            let path = Arc::from(file.path.as_str());
            if !preview_faces.is_empty() {
                // A variable file's instances install together: the file's action on its first.
                let actions = std::iter::once(action).chain(std::iter::repeat(Action::None));
                lines.extend(
                    preview_faces
                        .into_iter()
                        .zip(actions)
                        .enumerate()
                        .map(|(at, (face, action))| self.line(StyleKey::File(Arc::clone(&path), at), Owner::Preview, face, action)),
                );
            } else if self.panel.subsets.serves(self.family) {
                subset_files.push(n);
                self.subset_lines(file, path, action, &mut lines);
            } else {
                lines.push(StyleLine::new(StyleKey::File(path, 0), file_label(file), None, action));
            }
        }
        (lines, subset_files)
    }

    fn line(&self, key: StyleKey, owner: Owner, face: &FaceInfo, action: Action) -> StyleLine {
        let catalog = match owner {
            Owner::Installed => &self.panel.catalog,
            Owner::Preview => &self.panel.previews,
        };
        StyleLine::new(key, style_name(self.names, face), Some(HeldFace::local(owner, face.clone(), catalog)), action)
    }

    /// The rows of a file drawn by the preview service: a static file's one, or a variable file's named instances and
    /// the row that follows its axis sliders, all at coordinates of one subset that keeps every axis.
    fn subset_lines(&self, file: &FontFile, path: Arc<str>, action: Action, lines: &mut Vec<StyleLine>) {
        let (face, stock_selection) = self.subset(file).map_or((None, false), |(font, selected)| (Some(HeldFace::Subset(font)), selected));
        let start = lines.len();
        if !file.is_variable() {
            lines.push(StyleLine { stock_selection, ..StyleLine::new(StyleKey::File(path, 0), file_label(file), face, action) });
            return;
        }
        // A variable file installs whole: the file's action on its first row.
        if file.instances.is_empty() {
            lines.push(StyleLine::new(StyleKey::File(Arc::clone(&path), 0), self.words.default_style.as_str(), face.clone(), action));
        } else {
            let actions = std::iter::once(action).chain(std::iter::repeat(Action::None));
            lines.extend(file.instances.iter().zip(actions).enumerate().map(|(at, (instance, action))| {
                let coords = instance.coordinates.iter().filter_map(|(tag, v)| Some((axis_tag(tag)?, *v))).collect();
                StyleLine::new(StyleKey::File(Arc::clone(&path), at), instance.name.clone(), face.clone(), action).at(coords)
            }));
        }
        let values = self.panel.detail_axes.get(&file.sha256).cloned().unwrap_or_default();
        lines.push(StyleLine {
            sliders: true,
            ..StyleLine::new(StyleKey::File(path, lines.len() - start), file_label(file), face, Action::None).at(values)
        });
        for line in &mut lines[start..] {
            line.stock_selection = stock_selection;
        }
    }

    fn subset(&self, file: &FontFile) -> Option<(SubsetFont, bool)> {
        self.panel.subsets.detail_font(self.index, self.family, file, self.text)
    }

    /// The axes of the variable files among `files` that have a slider: the subset's own once it is here, else the index's
    /// ranges.
    fn axes(&self, files: &[usize]) -> Vec<FileAxes> {
        files
            .iter()
            .filter_map(|n| self.family.files.get(*n))
            .filter(|file| file.is_variable())
            .map(|file| {
                let own = self.subset(file).map(|(font, _)| read_axes(&font.bytes, 0)).filter(|axes| !axes.is_empty());
                FileAxes { sha256: file.sha256.clone(), label: file_label(file), axes: own.unwrap_or_else(|| index_axes(file)) }
            })
            .filter(|file| shown_axes(&file.axes, OPTICAL_SIZE).next().is_some())
            .collect()
    }
}

/// `tag` as an OpenType tag: four printable ASCII characters, spaces only at the end.
fn axis_tag(tag: &str) -> Option<[u8; 4]> {
    let tag: [u8; 4] = tag.as_bytes().try_into().ok()?;
    let printable = tag.iter().all(|b| (0x20..=0x7e).contains(b));
    let spaces_last = tag.iter().skip_while(|b| **b != b' ').all(|b| *b == b' ');
    (printable && spaces_last && tag[0] != b' ').then_some(tag)
}

/// A variable file's axes as the index gives them: its ranges about the file's default style.
fn index_axes(file: &FontFile) -> Vec<FontAxis> {
    file.axes
        .iter()
        .filter(|axis| axis.min < axis.max)
        .filter_map(|axis| {
            let tag = axis_tag(&axis.tag)?;
            let default = match &tag {
                b"wght" => f32::from(file.weight),
                b"wdth" => file.width,
                b"ital" => f32::from(u8::from(file.is_italic())),
                _ => 0.0,
            };
            Some(FontAxis::new(tag, "", axis.min, default.clamp(axis.min, axis.max), axis.max))
        })
        .collect()
}

fn family_facts(words: &DetailsWords, index: &Index, family: &Family, source: String) -> Vec<(Label, String)> {
    let scripts: Vec<&str> = family.scripts.iter().map(|id| script_name(index, id).unwrap_or(id)).collect();
    let mut facts = vec![(words.licence.clone(), licence_name(&family.license).to_owned())];
    if !scripts.is_empty() {
        facts.push((words.scripts.clone(), scripts.join(", ")));
    }
    facts.push((words.source.clone(), source));
    if let Some(copyright) = family.copyright.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
        facts.push((words.copyright.clone(), copyright.to_owned()));
    }
    facts
}
