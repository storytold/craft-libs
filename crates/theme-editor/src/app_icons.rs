//! The App icons panel: the app-icon set the theme names, each app's icon at the sizes an OS shows it, and the picked
//! app with Replace…, a drop slot, the small-size drawings and Revert.
//!
//! The panel sends set edits out as session edits and file work as [`AppIconsAction`]s. The host's [`AppIconsHost`] runs
//! those on the window's file service: it reads the picked or dropped SVG or PNG, checks it as the apps will
//! ([`check_app_icon_drawing`]) and sends it to the session as a set edit, or keeps the reason it was refused, which the
//! panel shows at the app.

use crate::code::{Coded, Mark};
use crate::editing::{ReadOnly, read_only_notice};
use crate::icons::{Picks, dropped};
use crate::selection::IconSlot;
use crate::session::{SessionEdit, SessionKey};
use crate::subject::{SuiteApp, ThemeWorkspace};
use craft_behavior::EditEvent;
use craft_host::{Files, PickRequest};
use craft_theme::app_icons::{AppIconSetDef, AppIconsEdit, Drawing, MAX_PNG_MASTER_BYTES, MAX_SMALL_BYTES, MAX_SVG_MASTER_BYTES, Png, SmallSize};
use craft_theme::variant::Tone;
use craft_theme::{AppId, ThemeDef};
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{Bind, Gap, OsFile, PlainData, Props as _, Scroll, Show as _, ShowContainer as _, ThemeScope};
use craft_ui::display::{AppIcon, AppIconSize, Shade, Text};
use craft_ui::form::{Field, Help};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::{AppIconSlot, check_app_icon_drawing};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use craft_ui::style::AppIconSets;
use craft_ui::text::TextField;
use egui::Ui;
use std::sync::Arc;

/// The sizes an app's row shows its icon at, in points: the sizes an OS lists apps at.
const ROW_ICON: u16 = 32;

/// The glyphs of a drawing the set holds and of one generated from the source.

/// The mark of an app the set draws and of one that shows the icon it ships.
pub(crate) const REPLACED: &str = "replaced";
pub(crate) const SHIPPED: &str = "shipped";

/// What the App icons panel asks the host to do with files.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AppIconsAction {
    /// Pick an SVG or PNG file to be the master of this app's icon.
    PickMaster(AppId),
    /// Pick an SVG or PNG file to be the drawing of this app's icon at a small size.
    PickSmall(AppId, SmallSize),
    /// Make the dropped file the master of this app's icon.
    DroppedMaster(AppId, OsFile),
    /// Make the dropped file the drawing of this app's icon at a small size.
    DroppedSmall(AppId, SmallSize, OsFile),
}

/// Why an app-icon edit or file was refused: the app it was for and the reason.
#[derive(Clone, Debug, PartialEq, Eq, PlainData)]
#[non_exhaustive]
pub struct AppIconRefusal {
    /// The app the edit or file was for.
    pub app: Option<AppId>,
    /// What was wrong, in words.
    pub reason: String,
}

/// The apps the App icons panel and preview list: the host's `apps`, then the apps the set draft has entries for, the
/// running app and the picked app, where the list lacks them (named by their ids).
pub(crate) fn app_rows(apps: &[SuiteApp], set: Option<&AppIconSetDef>, running: Option<&AppId>, picked: Option<&AppId>) -> Vec<SuiteApp> {
    let mut rows = apps.to_vec();
    let extra = set.into_iter().flat_map(|set| set.apps.keys()).chain(running).chain(picked);
    for id in extra {
        if !rows.iter().any(|row| row.id == *id) {
            rows.push(SuiteApp::new(id.clone(), id.as_str(), None));
        }
    }
    rows
}

/// The scope the icons draw in: the draft theme with its app-icon set, so a replacement shows as it will look.
pub(crate) fn draft_scope(theme: &Arc<ThemeDef>, sets: &Arc<AppIconSets>) -> ThemeScope {
    ThemeScope::new().theme(Arc::clone(theme)).app_icon_sets(Arc::clone(sets))
}

/// What the App icons panel shows.
pub(crate) struct AppIconsPanel<'a> {
    pub theme: &'a Arc<ThemeDef>,
    /// The set draft and the saved set.
    pub set: Option<&'a AppIconSetDef>,
    /// The sets the draft draws from.
    pub sets: Arc<AppIconSets>,
    /// The library's name of the set and how many other library themes name it.
    pub listed_name: Option<&'a str>,
    pub used_by: usize,
    pub rows: Vec<SuiteApp>,
    pub picked: Option<(AppId, IconSlot)>,
    pub read_only: Option<ReadOnly>,
}

/// What the App icons panel sent in a pass.
#[derive(Default)]
pub(crate) struct AppIconsOut {
    pub edits: Vec<SessionEdit>,
    pub actions: Vec<AppIconsAction>,
    /// The slot picked in this pass.
    pub select: Option<(AppId, IconSlot)>,
}

impl AppIconsPanel<'_> {
    pub(crate) fn show(self, ui: &mut Ui) -> AppIconsOut {
        let mut out = AppIconsOut::default();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            read_only_notice(ui, self.read_only);
            self.header(ui, &mut out);
            self.table(ui, &mut out);
            if self.editable()
                && let Some(id) = app_id_section(ui, "Add app", None)
            {
                out.select = Some((id, IconSlot::Source));
            }
        });
        out
    }

    fn editable(&self) -> bool {
        self.read_only.is_none()
    }

    /// The set's code with who else uses it, the coverage as `replaced / apps`, and New app-icon set for a theme that
    /// names none.
    fn header(&self, ui: &mut Ui, out: &mut AppIconsOut) {
        let named = self.theme.app_icons.as_ref();
        let title = match (self.set, named) {
            (Some(set), _) => Coded::new([], self.listed_name.unwrap_or(&set.name)),
            (None, Some(id)) if !id.is_builtin() => Coded::new([Mark::Issue], id.as_str()),
            (None, _) => Coded::new([], "shipped"),
        };
        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            title.show(ui);
            if self.used_by > 0 {
                Text::new(format!("×{}", self.used_by + 1)).shade(Shade::Muted).tooltip("Themes using this set").show(ui);
            }
            if let Some(set) = self.set {
                let replaced = self.rows.iter().filter(|row| set.apps.contains_key(&row.id)).count();
                Text::new(format!("{replaced} / {}", self.rows.len())).shade(Shade::Muted).tooltip("Apps replaced in the set").show(ui);
            } else if named.is_none_or(craft_theme::AppIconSetId::is_builtin) && self.editable() && Button::new("New set").show(ui).clicks > 0 {
                out.edits.push(SessionEdit::new_app_icons("New app-icon set"));
            }
        });
    }

    /// One row per app: its icon and name (the source), then one cell per small size. A cell shows its state by a
    /// glyph and picks its slot.
    fn table(&self, ui: &mut Ui, out: &mut AppIconsOut) {
        if self.rows.is_empty() {
            Text::new("—").shade(Shade::Faint).show(ui);
        }
        for row in &self.rows {
            let entry = self.set.and_then(|set| set.apps.get(&row.id));
            Row::new().gap(Gap::Item).show(ui, |ui, _| {
                Stack::new().theme(draft_scope(self.theme, &self.sets)).show(ui, |ui, _| {
                    AppIcon::of(row.name.clone(), row.id.as_str(), row.shipped.clone()).extent(AppIconSize::Real(ROW_ICON)).show(ui);
                });
                let mark = entry.map(|_| Mark::Replaced);
                if self.cell(ui, row, &IconSlot::Source, &row.name, mark) {
                    out.select = Some((row.id.clone(), IconSlot::Source));
                }
                for size in SmallSize::ALL {
                    let mark = match entry {
                        None => None,
                        Some(icon) if icon.sizes.contains_key(&size) => Some(Mark::Replaced),
                        Some(_) => Some(Mark::Generated),
                    };
                    if self.cell(ui, row, &IconSlot::Small(size), &size.px().to_string(), mark) {
                        out.select = Some((row.id.clone(), IconSlot::Small(size)));
                    }
                }
            });
        }
    }

    /// A cell's button: clicked in this pass. The picked slot's cell is a primary button.
    fn cell(&self, ui: &mut Ui, row: &SuiteApp, slot: &IconSlot, name: &str, mark: Option<Mark>) -> bool {
        let picked = self.picked.as_ref().is_some_and(|(app, at)| *app == row.id && at == slot);
        let label = mark.map_or_else(|| name.to_owned(), |mark| format!("{name} {}", mark.word()));
        let mut button = ToggleButton::new(label, Bind::given(picked)).painted(name.to_owned());
        if let Some(mark) = mark {
            button = button.icon(mark.icon());
        }
        button.show(ui).clicks > 0
    }
}

/// What a pick is for: an app's master or its drawing at a small size.
type Target = (AppId, Option<SmallSize>);

/// The host's side of the App icons panel: picks an SVG or PNG file for Replace… on the file service, reads picked and
/// dropped files, checks each as the apps will and sends the drawings that pass to the session as set edits.
#[derive(Default)]
pub struct AppIconsHost {
    picks: Picks<(SessionKey, Target)>,
}

impl AppIconsHost {
    /// Nothing asked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `action` for the session of `document`: a pick waits for its answer ([`poll`](Self::poll)), a dropped file
    /// is read and sent at once.
    pub fn run(&mut self, action: AppIconsAction, files: &dyn Files, workspace: &mut ThemeWorkspace, document: &SessionKey) {
        let pick = |picks: &mut Picks<(SessionKey, Target)>, target: Target| {
            let request = PickRequest::open("app-icon").title("Replace App Icon").filter("SVG or PNG image", &["svg", "png"]);
            picks.ask(files, request, (document.clone(), target));
        };
        match action {
            AppIconsAction::PickMaster(app) => pick(&mut self.picks, (app, None)),
            AppIconsAction::PickSmall(app, size) => pick(&mut self.picks, (app, Some(size))),
            AppIconsAction::DroppedMaster(app, file) => {
                let bytes = dropped(files, &file, limit(None));
                replace(workspace, document, (app, None), &file.name, bytes);
            }
            AppIconsAction::DroppedSmall(app, size, file) => {
                let bytes = dropped(files, &file, limit(Some(size)));
                replace(workspace, document, (app, Some(size)), &file.name, bytes);
            }
        }
    }

    /// Takes the answers of the picks in flight and sends what was picked to the document each was asked for.
    pub fn poll(&mut self, files: &dyn Files, workspace: &mut ThemeWorkspace) {
        // The limit depends on the slot: the largest of them reads, and `replace` checks the slot's own.
        for ((document, target), file, bytes) in self.picks.answered(files, MAX_PNG_MASTER_BYTES) {
            replace(workspace, &document, target, &file, bytes);
        }
    }
}

/// The most bytes a drawing in the slot may have: a PNG master is the largest.
fn limit(size: Option<SmallSize>) -> usize {
    if size.is_some() { MAX_SMALL_BYTES } else { MAX_PNG_MASTER_BYTES }
}

/// The drawing `bytes` of the file `file` hold for `slot`, when the apps can draw it: a PNG by its signature, else SVG
/// text.
fn drawing(file: &str, bytes: Vec<u8>, slot: AppIconSlot) -> Result<Drawing, String> {
    let size = match slot {
        AppIconSlot::Small(_) => MAX_SMALL_BYTES,
        _ => MAX_PNG_MASTER_BYTES,
    };
    if bytes.len() > size {
        return Err(format!("{file} is larger than {} KiB", size / 1024));
    }
    let drawing = match Png::read(Arc::from(bytes.as_slice())) {
        Some(png) => Drawing::Png(png),
        None => {
            if bytes.len() > MAX_SVG_MASTER_BYTES && slot == AppIconSlot::Master {
                return Err(format!("{file} is not a PNG, and an SVG master is at most {} KiB", MAX_SVG_MASTER_BYTES / 1024));
            }
            let text = String::from_utf8(bytes).map_err(|_| format!("{file} is not an SVG or PNG image"))?;
            Drawing::Svg(Arc::from(text))
        }
    };
    let bytes = match &drawing {
        Drawing::Png(png) => png.bytes().to_vec(),
        Drawing::Svg(text) => text.as_bytes().to_vec(),
    };
    check_app_icon_drawing(slot, &bytes).map_err(|reason| format!("{file} cannot be an app icon: {reason}"))?;
    Ok(drawing)
}

/// Sends the drawing of `file` as the master or small drawing `target` of the session of `document`, or keeps the
/// reason it was refused.
fn replace(workspace: &mut ThemeWorkspace, document: &SessionKey, target: Target, file: &str, bytes: Result<Vec<u8>, String>) {
    let (app, size) = target;
    let slot = size.map_or(AppIconSlot::Master, AppIconSlot::Small);
    match bytes.and_then(|bytes| drawing(file, bytes, slot)) {
        Ok(drawing) => {
            let edit = match size {
                Some(size) => AppIconsEdit::SetSmall { app, size, drawing },
                None => AppIconsEdit::SetMaster { app, drawing },
            };
            workspace.apply(document.clone(), vec![SessionEdit::app_icons(edit, "Replace app icon")]);
        }
        Err(reason) => *workspace.app_icon_refusal = Some(AppIconRefusal { app: Some(app), reason }),
    }
}

/// The text last typed into the add row that is not an app id, with the reason.
#[derive(Clone, Default)]
struct NotAnId(Option<String>);

/// A section called `title` with the "App id" field: the app id committed in this pass. Text that is not an id stays
/// under the field with the reason, and `refusal` shows when there is none. The App icons panel's add-by-id row is this.
pub(crate) fn app_id_section(ui: &mut Ui, title: &'static str, refusal: Option<Help>) -> Option<AppId> {
    let mut added = None;
    Section::fixed(title).show(ui, |ui, cx| {
        let typed_wrong = cx.memory::<NotAnId>().0.clone();
        let mut field = Field::new("App id".to_owned());
        if let Some(help) = typed_wrong.map(|why| Help::Status(Tone::Bad, why.into())).or_else(|| refusal.clone()) {
            field = field.help(help);
        }
        let mut verdict = None;
        field.show(ui, |ui, _| {
            let shown = TextField::new("App id", Bind::given(String::new())).show(ui);
            // The add is one step, made when the text is committed.
            for event in shown.events.iter() {
                if let EditEvent::Commit { after: text, .. } | EditEvent::Set { after: text, .. } = event {
                    verdict = Some(match AppId::parse(text.trim()) {
                        Ok(id) => {
                            added = Some(id);
                            None
                        }
                        Err(error) => Some(error.to_string()),
                    });
                }
            }
        });
        if let Some(verdict) = verdict {
            cx.memory::<NotAnId>().0 = verdict;
        }
    });
    added
}
