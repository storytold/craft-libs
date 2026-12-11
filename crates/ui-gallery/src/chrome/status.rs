//! The window's title and status bar for the theme workspaces. The status bar's items open the panel they count.

use crate::viewer::{PanelId, PreviewModes, Viewer};
use craft_behavior::IconId;
use craft_theme::variant::Tone;
use craft_theme::{AppId, Emphasis, Mode, Variant};
use craft_theme_editor::code::Mark;
use craft_theme_editor::{SuiteApp, ThemeSession, ThemeSource, ThemeStatus};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, MemoView, Outbox, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{AppIcon, AppIconSize};
use craft_ui::shell::Title;
use craft_ui::style::AppIconArt;
use egui::Ui;
use std::sync::Arc;

/// The window title: the shown theme, marked while it has unsaved changes, with the theme it is based on.
pub(super) fn title(viewer: &Viewer) -> Title {
    let Some(session) = viewer.themes.sessions.get(viewer.shown()) else { return Title::new("ThemeCraft") };
    let theme = session.shown();
    let base = theme.based_on.as_ref().map(|base| format!(" (based on {})", base.id)).unwrap_or_default();
    let text = format!("ThemeCraft \u{2014} {}{base}", theme.name);
    if ThemeSession::is_dirty(session) { Title::unsaved(text) } else { Title::new(text) }
}

/// The app of the scope, as props: its id and name, the icon it ships and that icon's content key.
#[derive(MemoProps)]
struct ScopedApp {
    #[memo_props(hash = "an id: a string")]
    id: AppId,
    name: String,
    art: Option<u64>,
    #[memo_props(covered_by = "art", reason = "the icon's content key covers every drawing")]
    shipped: Option<Arc<AppIconArt>>,
}

/// What the status bar reads: the tracked values behind its summary, so the bar runs again exactly when one changes.
#[derive(MemoProps)]
struct StatusProps<'a> {
    status: ThemeStatus<'a>,
    /// The document's name.
    name: String,
    /// What the document is: "built-in", "yours" or "copy".
    kind: &'static str,
    /// The name of the theme the document is based on.
    base: Option<String>,
    /// The preview shows both modes side by side.
    both: bool,
    /// The app the editor is scoped to, with the icon it ships.
    app: Option<ScopedApp>,
    opened: Outbox<'a, PanelId>,
}

/// The status bar of the theme workspaces: base, changes, issues, scope and mode, each a button that opens its panel.
pub(super) fn bar(ui: &mut Ui, viewer: &mut Viewer) {
    let appearance = viewer.shown_appearance(ui.ctx());
    let both = viewer.preview_state.modes == PreviewModes::Both;
    let mut opened = Vec::new();
    let app = (*viewer.themes.app).clone().map(|id| {
        let listed = (*viewer.themes.apps).iter().find(|app| app.id == id).cloned();
        let app = listed.unwrap_or_else(|| SuiteApp::new(id.clone(), id.as_str(), None));
        ScopedApp { art: app.shipped.as_ref().map(|art| art.key()), id: app.id, name: app.name, shipped: app.shipped }
    });
    let document = viewer.themes.sessions.get(viewer.shown()).map(|session| {
        let draft = session.draft();
        let base = viewer.theme_list.base(draft).map(|base| base.name.clone()).or_else(|| draft.based_on.as_ref().map(|base| base.id.to_string()));
        (draft.name.clone(), kind_of(session.source(), base.is_some()), base)
    });
    if let (Some(status), Some((name, kind, base))) = (viewer.themes.status(viewer.shown().clone(), appearance), document) {
        let props = StatusProps { status, name, kind, base, both, app, opened: Outbox::new(&mut opened) };
        let _ = MemoView::new("craft-ui-gallery.status", props, status_view).show(ui);
    }
    for panel in opened {
        viewer.show_panel(panel);
    }
}

/// The short label of a document: a built-in theme, one of yours, or a copy of another theme.
fn kind_of(source: &ThemeSource, based: bool) -> &'static str {
    match source {
        ThemeSource::Builtin | ThemeSource::Unloaded => "built-in",
        _ if based => "copy",
        _ => "yours",
    }
}

/// The status bar's leading items: the document's name and kind, then the theme it is based on. Each opens the
/// Library; the panel of the one clicked is returned.
pub fn document_items(ui: &mut Ui, name: &str, kind: &str, base: Option<&str>) -> Option<PanelId> {
    let mut opened = None;
    let mut item = |ui: &mut Ui, icon: Option<&'static str>, text: String, tooltip: &'static str| {
        let mut button = Button::new(text).variant(Variant::GHOST).tooltip(tooltip);
        if let Some(icon) = icon {
            button = button.icon(IconId::new(icon));
        }
        if clicked(&button.show(ui).response) {
            opened = Some(PanelId::Library);
        }
    };
    item(ui, None, format!("{name} \u{b7} {kind}"), "The open theme");
    if let Some(base) = base {
        item(ui, Some(Mark::Base.icon_name()), format!("based on {base}"), "Opens the Library");
    }
    opened
}

fn status_view(props: &mut StatusProps<'_>, ui: &mut Ui) {
    let StatusProps { status, name, kind, base, both, app, opened } = props;
    let summary = status.summary(ui.ctx());
    let mut item = |ui: &mut Ui, icon: Option<&'static str>, text: String, tooltip: &'static str, variant: Variant, panel: PanelId| {
        let mut button = Button::new(text).variant(variant).tooltip(tooltip);
        if let Some(icon) = icon {
            button = button.icon(IconId::new(icon));
        }
        if clicked(&button.show(ui).response) {
            opened.send(panel);
        }
    };
    let mut leading = None;
    let _ = Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
        leading = document_items(ui, name, kind, base.as_deref());
        item(ui, Some(Mark::Changed.icon_name()), summary.changes.to_string(), "Changes since saved", Variant::GHOST, PanelId::Changes);
        item(ui, Some(Mark::Issue.icon_name()), summary.issues.to_string(), "Contrast issues", Variant::GHOST, PanelId::Problems);
        match &*app {
            Some(app) => {
                // The app's own icon, then its name in the accent: the values shown are the app's.
                let _ = AppIcon::of(app.name.clone(), app.id.as_str(), app.shipped.clone()).extent(AppIconSize::Icon).show(ui);
                item(ui, None, app.name.clone(), "Only in this app", Variant::look(Emphasis::Ghost, Tone::Accent), PanelId::Basics);
            }
            None => item(ui, None, "All apps".to_owned(), "App scope", Variant::GHOST, PanelId::Basics),
        }
        let (icon, label) = match (*both, summary.mode) {
            (true, _) => ("split_vertical", "Light and dark"),
            (false, Mode::Light) => (Mark::Light.icon_name(), Mark::Light.word()),
            (false, _) => (Mark::Dark.icon_name(), Mark::Dark.word()),
        };
        item(ui, Some(icon), label.to_owned(), "Mode shown", Variant::GHOST, PanelId::Preview);
    });
    if let Some(panel) = leading {
        opened.send(panel);
    }
}
