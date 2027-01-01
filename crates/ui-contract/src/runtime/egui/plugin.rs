//! The plugin impl, its registration and hook order, and the plugin lock.

use crate::runtime::frame;
use egui::{Context, FullOutput, Plugin, RawInput, Ui};

/// The runtime's plugin. egui holds a plugin's mutex while it calls a hook, so the struct holds no state:
/// every record lives in context data behind its own lock.
#[derive(Default)]
struct RuntimePlugin {
    #[cfg(target_arch = "wasm32")]
    access: super::web_access::Bridge,
}

impl Plugin for RuntimePlugin {
    fn debug_name(&self) -> &'static str {
        "craft_ui.runtime"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        #[cfg(target_arch = "wasm32")]
        self.access.input(input);
        // The input of a window that shows a layer above the palettes goes to the layer's own window, ahead of the
        // filter: the window-input policy and an open platform menu treat it as that window's own.
        let lifted = crate::runtime::windows::lifted_input(ctx, input);
        let admitted = crate::runtime::egui::input_filter::input_hook(ctx, input);
        frame::input_hook(ctx, input, (lifted, admitted));
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        frame::begin_pass(ui);
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        crate::runtime::egui::access::note_pass_end(ui.ctx());
        frame::end_pass(ui);
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        crate::runtime::egui::sizing::note_foreign_output(ctx, output);
        let discarded = super::sizing::output_discarded(ctx, output);
        crate::runtime::windows::take_back_left_out(ctx, discarded);
        if crate::runtime::windows::closes_after_last_document(ctx, discarded) {
            super::viewports::close_root_in(ctx, output);
        }
        crate::runtime::windows::note_commands(ctx, super::viewports::commanded(output));
        // Dangling `controls` go first, so the settled tree the testing module reads is the one the platform gets.
        crate::runtime::egui::access::drop_dangling_relations(output);
        crate::runtime::egui::access::settle_output(ctx, output, discarded);
        #[cfg(target_arch = "wasm32")]
        if let Some(update) = &output.platform_output.accesskit_update {
            // A page has one viewport of its own, the root; the others show inside it.
            let settled = crate::runtime::egui::access::settled_tree(ctx, egui::ViewportId::ROOT);
            let none = std::collections::HashMap::new();
            self.access.output(update, settled.as_deref().map_or(&none, |tree| tree.own_sizes()));
        }
        crate::runtime::egui::output::open_requested(ctx, output);
    }
    #[cfg(target_arch = "wasm32")]
    fn on_exit(&mut self, _ctx: &Context) {
        self.access.close();
    }
}

/// Whether the runtime plugin is on `ctx`.
pub(crate) fn is_registered(ctx: &Context) -> bool {
    ctx.plugin_opt::<RuntimePlugin>().is_some()
}

/// Adds the runtime plugin to `ctx`.
pub(crate) fn register(ctx: &Context) {
    ctx.add_plugin(RuntimePlugin::default());
}

/// Opt this runtime into browser accessibility for its own canvas.
/// Call after registering the runtime and attaching the canvas to the document.
#[cfg(target_arch = "wasm32")]
pub fn attach_accessibility_canvas(ctx: &Context, canvas: &web_sys::HtmlCanvasElement) -> bool {
    let attached = ctx.plugin_opt::<RuntimePlugin>().is_some_and(|plugin| plugin.lock().access.attach(ctx, canvas));
    if attached {
        ctx.enable_accesskit();
        ctx.request_repaint();
    }
    attached
}
