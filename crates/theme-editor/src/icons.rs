//! The Icons panel: the pack the theme draws its icons from, its coverage and stroke width, a searchable grid of every
//! icon an app can draw, and the picked icon with Replace…, a drop slot and Revert.
//!
//! The panel sends pack edits out as session edits and file work as [`IconsAction`]s. The host's [`IconsHost`] runs
//! those on the window's file service: it reads the picked or dropped SVG, checks it and sends it to the session as a
//! pack edit, or keeps the reason it was refused, which the panel shows at the icon.

use crate::code::{Coded, Mark};
use crate::editing::{ReadOnly, read_only_notice};
use crate::session::{SessionEdit, SessionKey};
use crate::subject::ThemeWorkspace;
use craft_behavior::IconId;
use craft_host::{Files, PickId, PickRequest, Picked};
use craft_theme::icon_pack::{IconPackDef, MAX_DRAWING_BYTES, PackChange, PackEdit};
use craft_theme::{IconPackId, ThemeDef};
use craft_ui::buttons::Button;
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, Gap, OsFile, PlainData, Props as _, Scroll, Show as _, ShowContainer as _, ThemeScope};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::{IconPicker, IconPickerGroup, IconPickerItem};
use craft_ui::primitives::{IconSet, IconSpec, icon_names};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::IconPacks;
use egui::Ui;
use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

/// The stroke width "Rescale strokes" starts from: the view-box stroke of 24-unit drawings like the default set's.
pub(crate) const STROKE_WIDTH: f32 = 2.0;

/// The rows of cells the grid shows before it scrolls its own rows, under its search field, inside the panel's
/// scrolling body: the panel's header and the picked icon stay one scroll away in a short dock group.
const GRID_ROWS: u16 = 8;

/// The keyword a replaced icon's cell is also found by, and the mark the panel and the sheet show for it.
pub(crate) const REPLACED: &str = "replaced";

/// Which icons the grid shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Filter {
    #[default]
    All,
    Replaced,
    Missing,
}

/// The panel's filter, kept while the panel shows.
#[derive(Clone, Default)]
struct Shown(Filter);

/// The mark of an icon a theme's library pack does not draw: it shows the pack's base set.
pub(crate) const FALLBACK: &str = "fallback";

/// What the Icons panel asks the host to do with files.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IconsAction {
    /// Pick an SVG file to replace the icon called this.
    Pick(String),
    /// Replace the icon called this with the dropped SVG file.
    Dropped(String, OsFile),
}

/// Why a pack edit or an icon file was refused: the icon it was for (none for the stroke width) and the reason.
#[derive(Clone, Debug, PartialEq, Eq, PlainData)]
#[non_exhaustive]
pub struct IconRefusal {
    /// The icon the edit or file was for.
    pub icon: Option<String>,
    /// What was wrong, in words.
    pub reason: String,
}

/// The mark of the icon called `name` under a theme naming `pack_id` and drawing from `packs`: "replaced" when the
/// theme's library pack draws it, "fallback" when it does not; none under a built-in set.
pub(crate) fn mark(pack_id: Option<&IconPackId>, packs: &IconPacks, name: &str) -> Option<&'static str> {
    let id = pack_id.filter(|id| !id.is_builtin())?;
    Some(if packs.get(id).is_some_and(|pack| pack.draws(name)) { REPLACED } else { FALLBACK })
}

/// The icon called `name` as a cell or a picture shows it.
pub(crate) fn icon_of(name: &str) -> IconSpec<'static> {
    IconSpec::svg(IconId::from(Cow::Owned(name.to_owned())))
}

/// What the Icons panel shows.
pub(crate) struct IconsPanel<'a> {
    /// The theme draft and the pack draft with its saved version.
    pub theme: &'a Arc<ThemeDef>,
    pub pack: Option<&'a IconPackDef>,
    /// The packs the draft draws from.
    pub packs: Arc<IconPacks>,
    /// The library's name of the pack and how many other library themes name it.
    pub listed_name: Option<&'a str>,
    pub used_by: usize,
    /// The registered app icon names.
    pub app_names: &'a [&'static str],
    pub read_only: Option<ReadOnly>,
    pub refusal: Option<&'a IconRefusal>,
}

/// What the Icons panel sent in a pass.
#[derive(Default)]
pub(crate) struct IconsOut {
    pub edits: Vec<SessionEdit>,
    pub actions: Vec<IconsAction>,
}

impl IconsPanel<'_> {
    /// Shows the panel: the pack's header and the grid, whose pick is `icon`.
    pub(crate) fn show(self, ui: &mut Ui, mut icon: Bind<'_, Option<String>>) -> IconsOut {
        let mut out = IconsOut::default();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, cx| {
            read_only_notice(ui, self.read_only);
            self.header(ui, &mut out);
            let shown = cx.memory::<Shown>();
            let mut filter = shown.0;
            let entries = [Entry::new(Filter::All, "All"), Entry::new(Filter::Replaced, "Replaced"), Entry::new(Filter::Missing, "Missing")];
            let _ = Segmented::new("Filter", Bind::bound(&mut filter), &entries).show(ui);
            cx.memory::<Shown>().0 = filter;
            self.grid(ui, &mut icon, filter);
        });
        out
    }

    fn editable(&self) -> bool {
        self.read_only.is_none()
    }

    /// The pack's code with who else uses it, the coverage as `replaced / total`, the refusal of a stroke width, and
    /// New pack for a theme on a built-in set.
    fn header(&self, ui: &mut Ui, out: &mut IconsOut) {
        let named = self.theme.icon_pack.as_ref();
        let title = match (self.pack, named) {
            (Some(pack), _) => Coded::new([], self.listed_name.unwrap_or(&pack.name)),
            (None, Some(id)) if !id.is_builtin() => Coded::new([Mark::Issue], id.as_str()),
            (None, named) => Coded::new([Mark::Base], named.and_then(IconSet::of_pack).unwrap_or_default().title()),
        };
        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            title.show(ui);
            if self.used_by > 0 {
                Text::new(format!("×{}", self.used_by + 1)).shade(Shade::Muted).tooltip("Themes using this pack").show(ui);
            }
            if let Some(pack) = self.pack {
                let catalog = icon_names();
                let replaced = |names: &[&str]| names.iter().filter(|name| pack.icons.contains_key(**name)).count();
                let total = catalog.len() + self.app_names.len();
                let count = replaced(catalog) + replaced(self.app_names);
                Text::new(format!("{count} / {total}")).shade(Shade::Muted).tooltip("Icons replaced in the pack").show(ui);
            } else if named.is_none_or(IconPackId::is_builtin) && self.editable() && Button::new("New pack").show(ui).clicks > 0 {
                out.edits.push(SessionEdit::new_pack("New pack"));
            }
        });
        if let Some(refusal) = self.refusal.filter(|refusal| refusal.icon.is_none()) {
            Text::new(refusal.reason.clone()).shade(Shade::Muted).show(ui);
        }
    }

    /// The scope the icons draw in: the draft theme with its packs, so a replacement shows as it will look.
    fn scope(&self) -> ThemeScope {
        ThemeScope::new().theme(Arc::clone(self.theme)).icon_packs(Arc::clone(&self.packs))
    }

    /// Every icon an app can draw, in the groups Catalog, App icons and Unused, searchable; a replaced icon is also
    /// shown or hidden by `filter`.
    fn grid(&self, ui: &mut Ui, icon: &mut Bind<'_, Option<String>>, filter: Filter) {
        let replaced = |name: &str| self.pack.is_some_and(|pack| pack.icons.contains_key(name));
        let shown = |name: &str| match filter {
            Filter::All => true,
            Filter::Replaced => replaced(name),
            Filter::Missing => !replaced(name),
        };
        let item = |name: &str| IconPickerItem::new(name.to_owned(), name.to_owned()).icon(icon_of(name));
        let catalog = icon_names();
        let mut groups = vec![
            IconPickerGroup::new("Catalog", catalog.iter().filter(|name| shown(name)).map(|name| item(name)).collect()),
            IconPickerGroup::new("App icons", self.app_names.iter().filter(|name| shown(name)).map(|name| item(name)).collect()),
        ];
        let unused: Vec<_> = self
            .pack
            .into_iter()
            .flat_map(|pack| pack.icons.keys())
            .filter(|name| catalog.binary_search(&name.as_str()).is_err() && self.app_names.binary_search(&name.as_str()).is_err())
            .map(|name| item(name))
            .collect();
        if !unused.is_empty() {
            groups.push(IconPickerGroup::new("Unused", unused));
        }
        Stack::new().fill_width().theme(self.scope()).show(ui, |ui, _| {
            IconPicker::new("Icons", icon.reborrowed(), &groups).max_rows(GRID_ROWS).show(ui);
        });
    }
}

/// The difference of the icon called `name` in the `pack` draft from the `saved` pack, if it has one.
pub(crate) fn change(pack: Option<&IconPackDef>, saved: Option<&IconPackDef>, name: &str) -> Option<PackChange> {
    let draft = pack?.icons.get(name).cloned();
    let saved = saved.and_then(|saved| saved.icons.get(name).cloned());
    (draft != saved).then(|| PackChange::Icon { name: name.to_owned(), saved, draft })
}

/// Whether `file` is an SVG file, by its name or, while the OS tells only a hovered file's type, by its media type.
pub(crate) fn is_svg(file: &OsFile) -> bool {
    file.name.to_ascii_lowercase().ends_with(".svg") || file.mime == "image/svg+xml"
}

/// Picks in flight on the file service, each with what it is for (`T`), shared by the hosts of the Icons and App icons
/// panels: they start a pick, take its answer and read what was picked within a size limit.
pub(crate) struct Picks<T> {
    waiting: Vec<(PickId, T)>,
}

impl<T> Default for Picks<T> {
    fn default() -> Self {
        Picks { waiting: Vec::new() }
    }
}

impl<T> Picks<T> {
    /// Starts `request`, kept for `what`.
    pub(crate) fn ask(&mut self, files: &dyn Files, request: PickRequest, what: T) {
        self.waiting.push((files.pick(request), what));
    }

    /// The answers that have arrived: for each, what the pick was for, the picked file's name and its bytes (over
    /// `limit` bytes: the reason it is refused). A cancelled pick gives nothing.
    pub(crate) fn answered(&mut self, files: &dyn Files, limit: usize) -> Vec<(T, String, Result<Vec<u8>, String>)> {
        let mut answered = Vec::new();
        for (id, what) in std::mem::take(&mut self.waiting) {
            match files.take_answer(id) {
                None => self.waiting.push((id, what)),
                Some(Picked::Paths(paths)) => {
                    if let Some(path) = paths.first() {
                        let file = path.file_name().map_or_else(|| path.display().to_string(), |file| file.to_string_lossy().into_owned());
                        let bytes = read(files, &file, path, limit);
                        answered.push((what, file, bytes));
                    }
                }
                Some(Picked::Contents(mut picked)) => {
                    if !picked.is_empty() {
                        let (file, bytes) = picked.swap_remove(0);
                        let bytes = if bytes.len() > limit { Err(too_large(&file, limit)) } else { Ok(bytes) };
                        answered.push((what, file, bytes));
                    }
                }
                Some(_) => {}
            }
        }
        answered
    }
}

/// The bytes of the dropped `file`, within `limit` bytes.
pub(crate) fn dropped(files: &dyn Files, file: &OsFile, limit: usize) -> Result<Vec<u8>, String> {
    match (&file.bytes, &file.path) {
        (Some(bytes), _) if bytes.len() > limit => Err(too_large(&file.name, limit)),
        (Some(bytes), _) => Ok(bytes.to_vec()),
        (None, Some(path)) => read(files, &file.name, path, limit),
        (None, None) => Err(format!("{} has no content", file.name)),
    }
}

/// The host's side of the Icons panel: picks an SVG file for Replace… on the file service, reads picked and dropped
/// files, and sends each drawing that passes the checks to the session as a pack edit.
#[derive(Default)]
pub struct IconsHost {
    /// Picks in flight, with the document and icon each is for.
    picks: Picks<(SessionKey, String)>,
}

impl IconsHost {
    /// Nothing asked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `action` for the session of `document`: a pick waits for its answer ([`poll`](Self::poll)), a dropped file
    /// is read and sent at once.
    pub fn run(&mut self, action: IconsAction, files: &dyn Files, workspace: &mut ThemeWorkspace, document: &SessionKey) {
        match action {
            IconsAction::Pick(name) => {
                let request = PickRequest::open("icon").title("Replace Icon").filter("SVG image", &["svg"]);
                self.picks.ask(files, request, (document.clone(), name));
            }
            IconsAction::Dropped(name, file) => {
                let bytes = dropped(files, &file, MAX_DRAWING_BYTES);
                replace(workspace, document, name, &file.name, bytes);
            }
        }
    }

    /// Takes the answers of the picks in flight and sends what was picked to the document each was asked for.
    pub fn poll(&mut self, files: &dyn Files, workspace: &mut ThemeWorkspace) {
        for ((document, name), file, bytes) in self.picks.answered(files, MAX_DRAWING_BYTES) {
            replace(workspace, &document, name, &file, bytes);
        }
    }
}

/// The bytes of the file at `path`, named `file` in the reason; a file over `limit` bytes is refused unread.
fn read(files: &dyn Files, file: &str, path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    if let Ok((_, len)) = files.read_metadata(path)
        && len > limit as u64
    {
        return Err(too_large(file, limit));
    }
    files.read(path).map_err(|error| format!("{file} cannot be read: {error}"))
}

fn too_large(file: &str, limit: usize) -> String {
    match limit {
        limit if limit >= 1024 * 1024 => format!("{file} is larger than {} MiB", limit / (1024 * 1024)),
        limit => format!("{file} is larger than {} KiB", limit / 1024),
    }
}

/// The drawing `bytes` of the file `file` hold, when an icon pack can hold it.
fn drawing(file: &str, bytes: Vec<u8>) -> Result<Arc<str>, String> {
    if bytes.len() > MAX_DRAWING_BYTES {
        return Err(too_large(file, MAX_DRAWING_BYTES));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{file} is not UTF-8 text"))?;
    craft_ui::primitives::check_icon_svg(&text).map_err(|reason| format!("{file} is not an SVG drawing: {reason}"))?;
    Ok(Arc::from(text))
}

/// Sends the drawing of `file` as the icon `name` of the session of `document`, or keeps the reason it was refused.
fn replace(workspace: &mut ThemeWorkspace, document: &SessionKey, name: String, file: &str, bytes: Result<Vec<u8>, String>) {
    match bytes.and_then(|bytes| drawing(file, bytes)) {
        Ok(svg) => workspace.apply(document.clone(), vec![SessionEdit::pack(PackEdit::SetIcon { name, svg }, "Replace icon")]),
        Err(reason) => *workspace.icon_refusal = Some(IconRefusal { icon: Some(name), reason }),
    }
}
