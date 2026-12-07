//! The window's title and status bar for the theme workspaces. The status bar's items open the panel they count.

use crate::viewer::{PanelId, PreviewModes, Viewer};
use craft_theme::{Mode, Variant};
use craft_theme_editor::{ThemeSession, ThemeStatus};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, MemoView, Outbox, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::shell::Title;
use egui::Ui;

/// The window title: the shown theme, marked while it has unsaved changes, with the theme it is based on.
pub(super) fn title(viewer: &Viewer) -> Title {
    let Some(session) = viewer.themes.sessions.get(viewer.shown()) else { return Title::new("ThemeCraft") };
    let theme = session.shown();
    let base = theme.based_on.as_ref().map(|base| format!("  \u{2282} {}", base.id)).unwrap_or_default();
    let text = format!("ThemeCraft \u{2014} {}{base}", theme.name);
    if ThemeSession::is_dirty(session) { Title::unsaved(text) } else { Title::new(text) }
}

/// What the status bar reads: the tracked values behind its summary, so the bar runs again exactly when one changes.
#[derive(MemoProps)]
struct StatusProps<'a> {
    status: ThemeStatus<'a>,
    /// The preview shows both modes side by side.
    both: bool,
    opened: Outbox<'a, PanelId>,
}

/// The status bar of the theme workspaces: base, changes, issues, scope and mode, each a button that opens its panel.
pub(super) fn bar(ui: &mut Ui, viewer: &mut Viewer) {
    let appearance = viewer.shown_appearance(ui.ctx());
    let both = viewer.preview_state.modes == PreviewModes::Both;
    let mut opened = Vec::new();
    if let Some(status) = viewer.themes.status(viewer.shown().clone(), appearance) {
        let _ = MemoView::new("craft-ui-gallery.status", StatusProps { status, both, opened: Outbox::new(&mut opened) }, status_view).show(ui);
    }
    for panel in opened {
        viewer.show_panel(panel);
    }
}

fn status_view(props: &mut StatusProps<'_>, ui: &mut Ui) {
    let summary = props.status.summary(ui.ctx());
    let opened = &mut props.opened;
    let mut item = |ui: &mut Ui, text: String, tooltip: &'static str, variant: Variant, panel: PanelId| {
        if clicked(&Button::new(text).variant(variant).tooltip(tooltip).show(ui).response) {
            opened.send(panel);
        }
    };
    let _ = Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
        if let Some(base) = &summary.base {
            item(ui, format!("\u{2282} {base}"), "Based on", Variant::GHOST, PanelId::Library);
        }
        item(ui, format!("\u{25CF} {}", summary.changes), "Changes since saved", Variant::GHOST, PanelId::Changes);
        item(ui, format!("\u{26A0} {}", summary.issues), "Contrast issues", Variant::GHOST, PanelId::Problems);
        match &summary.app {
            Some(app) => item(ui, app.to_string(), "Only in this app", Variant::SECONDARY, PanelId::Basics),
            None => item(ui, "All apps".to_owned(), "Scope", Variant::GHOST, PanelId::Basics),
        }
        let mode = match (props.both, summary.mode) {
            (true, _) => "\u{2600}\u{263E}",
            (false, Mode::Light) => "\u{2600}",
            (false, _) => "\u{263E}",
        };
        item(ui, mode.to_owned(), "Mode shown", Variant::GHOST, PanelId::Preview);
    });
}
