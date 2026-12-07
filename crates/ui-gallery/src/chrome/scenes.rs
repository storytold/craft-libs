//! The scenes the theme workspace's preview shows: one function body per [`Preview`], and the match is the registry.

use super::dock::GalleryDock;
use crate::mock::EditorMock;
use crate::viewer::{PanelId, Preview};
use craft_ui::contract::Bind;
use egui::Ui;

/// Shows `scene` in the preview's body, under the screen mode the scene previews share.
pub(super) fn show(dock: &mut GalleryDock<'_>, ui: &mut Ui, scene: Preview) {
    match scene {
        Preview::CanvasApp => {
            EditorMock::new("Preview", &mut *dock.app).screen_mode(Bind::bound(&mut *dock.scene_mode)).show(ui);
        }
        Preview::Components => dock.centre_body(ui, &PanelId::Preview),
        Preview::Icons => dock.theme.icon_sheet(ui),
        Preview::AppIcons => dock.theme.app_icon_sheet(ui),
    }
}
