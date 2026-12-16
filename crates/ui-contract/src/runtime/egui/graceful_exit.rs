//! The plugin that tells the window host the integration is shutting down, so the root's Standard placement becomes
//! available to the application's final save.

use egui::{Context, Plugin};

/// egui holds a plugin's mutex while it calls a hook, so the struct holds no state.
struct GracefulExitPlugin;

impl Plugin for GracefulExitPlugin {
    fn debug_name(&self) -> &'static str {
        "craft_ui.graceful_exit"
    }

    fn on_exit(&mut self, ctx: &Context) {
        crate::runtime::windows::on_exit(ctx);
    }
}

/// Registers the plugin on `ctx`; egui keeps one of each type.
pub(crate) fn ensure_plugin(ctx: &Context) {
    ctx.add_plugin(GracefulExitPlugin);
}
