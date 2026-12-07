//! The App icons panel: the app-icon set the theme names, each app's icon at the sizes an OS shows it, and the picked
//! app with Replace…, a drop slot, the small-size drawings and Revert.
//!
//! The panel sends set edits out as session edits and file work as [`AppIconsAction`]s. The host's [`AppIconsHost`] runs
//! those on the window's file service: it reads the picked or dropped SVG or PNG, checks it as the apps will
//! ([`check_app_icon_drawing`]) and sends it to the session as a set edit, or keeps the reason it was refused, which the
//! panel shows at the app.

use crate::editing::{ReadOnly, read_only_notice};
use crate::icons::{Picks, dropped};
use crate::session::{SessionEdit, SessionKey};
use crate::subject::{SuiteApp, ThemeWorkspace};
use craft_behavior::EditEvent;
use craft_host::{Files, PickRequest};
use craft_theme::app_icons::{AppIconSetDef, AppIconsEdit, Drawing, MAX_PNG_MASTER_BYTES, MAX_SMALL_BYTES, MAX_SVG_MASTER_BYTES, Png, SmallSize};
use craft_theme::variant::Tone;
use craft_theme::{AppId, ThemeDef};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Gap, OsFile, OsFiles, PlainData, Props as _, Scroll, Show as _, ShowContainer as _, ThemeScope};
use craft_ui::display::{AppIcon, AppIconSize, Shade, Text};
use craft_ui::form::{Field, Help};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::{AppIconSlot, check_app_icon_drawing};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::{DropAction, Section};
use craft_ui::style::{AppIconSets, TypeRole};
use craft_ui::text::TextField;
use egui::Ui;
use std::sync::Arc;

/// The sizes an app's row shows its icon at, in points: the sizes an OS lists apps at.
const ROW_SIZES: [u16; 3] = [16, 32, 64];

/// The size the picked app's master is shown at.
const MASTER_SIZE: u16 = 128;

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
    pub saved: Option<&'a AppIconSetDef>,
    /// The sets the draft draws from.
    pub sets: Arc<AppIconSets>,
    /// The library's name of the set and how many other library themes name it.
    pub listed_name: Option<&'a str>,
    pub used_by: usize,
    pub rows: Vec<SuiteApp>,
    pub picked: Option<AppId>,
    pub read_only: Option<ReadOnly>,
    pub refusal: Option<&'a AppIconRefusal>,
}

/// What the App icons panel sent in a pass.
#[derive(Default)]
pub(crate) struct AppIconsOut {
    pub edits: Vec<SessionEdit>,
    pub actions: Vec<AppIconsAction>,
    /// The app picked in this pass.
    pub picked: Option<AppId>,
}

impl AppIconsPanel<'_> {
    pub(crate) fn show(self, ui: &mut Ui) -> AppIconsOut {
        let mut out = AppIconsOut::default();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            read_only_notice(ui, self.read_only);
            self.header(ui, &mut out);
            self.list(ui, &mut out);
            if self.editable()
                && let Some(id) = app_id_section(ui, "Add app", None)
            {
                out.picked = Some(id);
            }
            self.selected(ui, &mut out);
        });
        out
    }

    fn editable(&self) -> bool {
        self.read_only.is_none()
    }

    /// The set's name, who else uses it, its coverage, and New app-icon set for a theme that names none.
    fn header(&self, ui: &mut Ui, out: &mut AppIconsOut) {
        let named = self.theme.app_icons.as_ref();
        Section::fixed("App icons").show(ui, |ui, _| {
            let title = match (self.set, named) {
                (Some(set), _) => self.listed_name.unwrap_or(&set.name).to_owned(),
                (None, Some(id)) if !id.is_builtin() => format!("{} (not installed)", id.as_str()),
                (None, _) => "Shipped icons".to_owned(),
            };
            Text::new(title).show(ui);
            if self.used_by > 0 {
                let themes = if self.used_by == 1 { "1 other theme".to_owned() } else { format!("{} other themes", self.used_by) };
                Text::new(format!("Used by {themes}")).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            }
            if let Some(set) = self.set {
                let replaced = self.rows.iter().filter(|row| set.apps.contains_key(&row.id)).count();
                let words = format!("{replaced} of {} apps replaced", self.rows.len());
                Text::new(words).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            } else if named.is_none_or(craft_theme::AppIconSetId::is_builtin) && self.editable() {
                Text::new("Apps show the icons they ship; a set replaces them one by one").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                if Button::new("New app-icon set").show(ui).clicks > 0 {
                    out.edits.push(SessionEdit::new_app_icons("New app-icon set"));
                }
            }
        });
    }

    /// One row per app: its icon at the sizes of [`ROW_SIZES`], its name, its mark and Edit, which picks it.
    fn list(&self, ui: &mut Ui, out: &mut AppIconsOut) {
        Section::fixed("Apps").show(ui, |ui, _| {
            if self.rows.is_empty() {
                Text::new("The host lists no apps; add one by its id").shade(Shade::Faint).show(ui);
            }
            for row in &self.rows {
                Row::new().gap(Gap::Item).show(ui, |ui, _| {
                    Stack::new().theme(draft_scope(self.theme, &self.sets)).show(ui, |ui, _| {
                        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                            for side in ROW_SIZES {
                                AppIcon::of(row.name.clone(), row.id.as_str(), row.shipped.clone()).extent(AppIconSize::Real(side)).show(ui);
                            }
                        });
                    });
                    Text::new(row.name.clone()).show(ui);
                    Text::new(self.mark(&row.id)).shade(Shade::Muted).show(ui);
                    if Button::new("Edit").show(ui).clicks > 0 {
                        out.picked = Some(row.id.clone());
                    }
                });
            }
        });
    }

    fn mark(&self, app: &AppId) -> &'static str {
        if self.set.is_some_and(|set| set.apps.contains_key(app)) { REPLACED } else { SHIPPED }
    }

    /// The picked app with its master and small drawings, the drop slots around them, Replace…, Remove and Revert; the
    /// refusal of a file or edit for it is its field's help line.
    fn selected(&self, ui: &mut Ui, out: &mut AppIconsOut) {
        let Some(row) = self.picked.as_ref().and_then(|id| self.rows.iter().find(|row| row.id == *id)) else {
            Text::new("Pick an app to replace its icon").shade(Shade::Faint).show(ui);
            return;
        };
        let app = row.id.clone();
        let takes = self.set.is_some() && self.editable();
        let entry = self.set.and_then(|set| set.apps.get(&app));
        let mut field = Field::new(row.name.clone());
        if let Some(refusal) = self.refusal.filter(|refusal| refusal.app.as_ref() == Some(&app)) {
            field = field.help(Help::Status(Tone::Bad, refusal.reason.clone().into()));
        }
        field.show(ui, |ui, _| {
            let slot = DropAction::<OsFiles>::new(|files: &OsFiles| files.files.iter().any(is_drawing)).enabled(takes).show(ui, |ui, _| {
                Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                    Stack::new().theme(draft_scope(self.theme, &self.sets)).show(ui, |ui, _| {
                        AppIcon::of(row.name.clone(), app.as_str(), row.shipped.clone()).extent(AppIconSize::Real(MASTER_SIZE)).show(ui);
                    });
                    let words = if takes { "Drop an SVG or PNG file here to replace the master" } else { self.mark(&app) };
                    Text::new(words).shade(Shade::Muted).show(ui);
                });
            });
            if let Some(file) = slot.output.dropped.and_then(|files| files.files.into_iter().find(is_drawing)) {
                out.actions.push(AppIconsAction::DroppedMaster(app.clone(), file));
            }
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                if Button::new("Replace master…").enabled(takes).show(ui).clicks > 0 {
                    out.actions.push(AppIconsAction::PickMaster(app.clone()));
                }
                let saved = self.saved.and_then(|saved| saved.apps.get(&app));
                let edit = match (entry, saved) {
                    (Some(draft), Some(saved)) if draft != saved => Some(AppIconsEdit::SetApp { app: app.clone(), icon: saved.clone() }),
                    (Some(_), None) => Some(AppIconsEdit::RemoveApp { app: app.clone() }),
                    (None, Some(saved)) => Some(AppIconsEdit::SetApp { app: app.clone(), icon: saved.clone() }),
                    _ => None,
                };
                let revert = edit.is_some();
                if Button::new("Revert").enabled(takes && revert).show(ui).clicks > 0
                    && let Some(edit) = edit
                {
                    out.edits.push(SessionEdit::app_icons(edit, "Revert app icon"));
                }
            });
            for size in SmallSize::ALL {
                self.small(ui, row, size, entry.is_some_and(|icon| icon.sizes.contains_key(&size)), takes, out);
            }
        });
    }

    /// The drawing of the picked app at one small size: shown at that size, with its mark, Replace… and Remove.
    fn small(&self, ui: &mut Ui, row: &SuiteApp, size: SmallSize, own: bool, takes: bool, out: &mut AppIconsOut) {
        let slot = DropAction::<OsFiles>::new(|files: &OsFiles| files.files.iter().any(is_drawing))
            .enabled(takes && self.set.is_some_and(|set| set.apps.contains_key(&row.id)));
        let shown = slot.show(ui, |ui, _| {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Stack::new().theme(draft_scope(self.theme, &self.sets)).show(ui, |ui, _| {
                    AppIcon::of(row.name.clone(), row.id.as_str(), row.shipped.clone()).extent(AppIconSize::Real(size.px() as u16)).show(ui);
                });
                let mark = if own { "own drawing" } else { "from the master" };
                Text::new(format!("{} px: {mark}", size.px())).shade(Shade::Muted).show(ui);
                let present = self.set.is_some_and(|set| set.apps.contains_key(&row.id));
                if Button::new(format!("Replace {} px…", size.px())).enabled(takes && present).show(ui).clicks > 0 {
                    out.actions.push(AppIconsAction::PickSmall(row.id.clone(), size));
                }
                if own && Button::new(format!("Remove {} px", size.px())).enabled(takes).show(ui).clicks > 0 {
                    out.edits.push(SessionEdit::app_icons(AppIconsEdit::RemoveSmall { app: row.id.clone(), size }, "Remove small drawing"));
                }
            });
        });
        if let Some(file) = shown.output.dropped.and_then(|files| files.files.into_iter().find(is_drawing)) {
            out.actions.push(AppIconsAction::DroppedSmall(row.id.clone(), size, file));
        }
    }
}

/// Whether `file` is an SVG or PNG file, by its name or, while the OS tells only a hovered file's type, by its media
/// type.
fn is_drawing(file: &OsFile) -> bool {
    let name = file.name.to_ascii_lowercase();
    name.ends_with(".svg") || name.ends_with(".png") || file.mime == "image/svg+xml" || file.mime == "image/png"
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
